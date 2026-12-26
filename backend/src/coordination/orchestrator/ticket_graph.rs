use crate::integrations::external::LinearAssignedIssue;
use crate::models::Project;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TicketReadiness {
    Ready,
    Staged,
    BlockedInLinear,
    Held,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TicketWaveCandidate {
    pub identifier: String,
    pub id: String,
    pub title: String,
    pub url: String,
    pub priority: i64,
    pub priority_label: String,
    pub state_name: String,
    pub state_type: String,
    pub team_key: String,
    pub project_name: Option<String>,
    pub target_project_id: Option<String>,
    pub target_project_name: Option<String>,
    pub wave: usize,
    pub readiness: TicketReadiness,
    pub unblock_count: usize,
    pub blocked_by_keys: Vec<String>,
    pub blocks_keys: Vec<String>,
    pub related_keys: Vec<String>,
    pub related_cluster_id: Option<String>,
    pub cycle_warning: bool,
    pub active_thread_ids: Vec<String>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TicketWaveResponse {
    pub configured: bool,
    pub autopilot: bool,
    pub fetched_at: Option<String>,
    pub truncated: bool,
    pub candidates: Vec<TicketWaveCandidate>,
    pub error: Option<String>,
}

fn norm_key(raw: &str) -> String {
    raw.trim().to_ascii_uppercase()
}

fn is_open_state_type(state_type: &str) -> bool {
    !matches!(
        state_type.trim().to_ascii_lowercase().as_str(),
        "completed" | "canceled" | "duplicate"
    )
}

fn priority_rank(priority: u8) -> u8 {
    match priority {
        1 => 0,
        2 => 1,
        3 => 2,
        4 => 3,
        _ => 4,
    }
}

fn state_rank(state_type: &str) -> u8 {
    match state_type.trim().to_ascii_lowercase().as_str() {
        "started" => 0,
        "unstarted" => 1,
        "backlog" => 2,
        _ => 3,
    }
}

fn readiness_bucket(readiness: TicketReadiness) -> u8 {
    match readiness {
        TicketReadiness::Ready => 0,
        TicketReadiness::Staged => 1,
        TicketReadiness::Held => 2,
        TicketReadiness::BlockedInLinear => 3,
    }
}

fn map_target_project(issue: &LinearAssignedIssue, projects: &[Project]) -> (Option<String>, Option<String>) {
    if let Some(lin_proj) = &issue.project {
        if let Some(matched) = projects
            .iter()
            .find(|p| p.linear_project_ids.iter().any(|id| id == &lin_proj.id))
        {
            return (Some(matched.id.clone()), Some(matched.name.clone()));
        }
    }
    let team = issue.team_key.trim();
    if !team.is_empty() {
        if let Some(matched) = projects.iter().find(|p| {
            p.linear_team_keys
                .iter()
                .any(|k| k.trim().eq_ignore_ascii_case(team))
        }) {
            return (Some(matched.id.clone()), Some(matched.name.clone()));
        }
    }
    (None, None)
}

fn find_cycle(
    keys: &BTreeSet<String>,
    blocks: &BTreeMap<String, BTreeSet<String>>,
) -> Option<Vec<String>> {
    let mut state: HashMap<String, u8> = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut index_in_stack: HashMap<String, usize> = HashMap::new();

    fn dfs(
        node: &str,
        blocks: &BTreeMap<String, BTreeSet<String>>,
        state: &mut HashMap<String, u8>,
        stack: &mut Vec<String>,
        index_in_stack: &mut HashMap<String, usize>,
    ) -> Option<Vec<String>> {
        state.insert(node.to_string(), 1);
        index_in_stack.insert(node.to_string(), stack.len());
        stack.push(node.to_string());

        if let Some(neighbors) = blocks.get(node) {
            for next in neighbors {
                match state.get(next).copied().unwrap_or(0) {
                    0 => {
                        if let Some(cycle) = dfs(next, blocks, state, stack, index_in_stack) {
                            return Some(cycle);
                        }
                    }
                    1 => {
                        let start = index_in_stack[next];
                        return Some(stack[start..].to_vec());
                    }
                    _ => {}
                }
            }
        }

        stack.pop();
        index_in_stack.remove(node);
        state.insert(node.to_string(), 2);
        None
    }

    for key in keys {
        if state.get(key).copied().unwrap_or(0) == 0 {
            if let Some(cycle) = dfs(key, blocks, &mut state, &mut stack, &mut index_in_stack) {
                return Some(cycle);
            }
        }
    }
    None
}

fn compute_wave(
    key: &str,
    readiness_map: &BTreeMap<String, TicketReadiness>,
    internal_blocked_by: &BTreeMap<String, BTreeSet<String>>,
    memo: &mut HashMap<String, usize>,
) -> usize {
    if let Some(&w) = memo.get(key) {
        return w;
    }
    let readiness = readiness_map
        .get(key)
        .copied()
        .unwrap_or(TicketReadiness::Ready);
    let wave = match readiness {
        TicketReadiness::Held | TicketReadiness::BlockedInLinear | TicketReadiness::Ready => 0,
        TicketReadiness::Staged => {
            let max_blocker = internal_blocked_by
                .get(key)
                .into_iter()
                .flat_map(|s| s.iter())
                .map(|blocker| compute_wave(blocker, readiness_map, internal_blocked_by, memo))
                .max()
                .unwrap_or(0);
            1 + max_blocker
        }
    };
    memo.insert(key.to_string(), wave);
    wave
}

pub fn build_ticket_waves(
    issues: &[LinearAssignedIssue],
    projects: &[Project],
    active_threads_by_key: &HashMap<String, Vec<String>>,
) -> Vec<TicketWaveCandidate> {
    let active_norm: HashMap<String, Vec<String>> = active_threads_by_key
        .iter()
        .filter(|(_, ids)| !ids.is_empty())
        .map(|(k, v)| (norm_key(k), v.clone()))
        .collect();

    let mut open_by_key: BTreeMap<String, &LinearAssignedIssue> = BTreeMap::new();
    for issue in issues {
        if !is_open_state_type(&issue.state.state_type) {
            continue;
        }
        let key = norm_key(&issue.identifier);
        if key.is_empty() {
            continue;
        }
        open_by_key.entry(key).or_insert(issue);
    }

    let mut suppressed_keys: BTreeSet<String> = BTreeSet::new();
    for (key, issue) in &open_by_key {
        let is_duplicate = issue.relations.iter().any(|rel| {
            if rel.inverse || !rel.relation_type.trim().eq_ignore_ascii_case("duplicate") {
                return false;
            }
            let target_key = norm_key(&rel.issue_identifier);
            !target_key.is_empty() && target_key != *key && is_open_state_type(&rel.issue_state_type)
        });
        if is_duplicate {
            suppressed_keys.insert(key.clone());
        }
    }

    let candidate_keys: BTreeSet<String> = open_by_key
        .keys()
        .filter(|k| !suppressed_keys.contains(*k))
        .cloned()
        .collect();

    let mut internal_blocks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut internal_blocked_by: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut external_blockers: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut external_blocks: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut related_adj: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for key in &candidate_keys {
        internal_blocks.entry(key.clone()).or_default();
        internal_blocked_by.entry(key.clone()).or_default();
        external_blockers.entry(key.clone()).or_default();
        external_blocks.entry(key.clone()).or_default();
        related_adj.entry(key.clone()).or_default();
    }

    let mut add_hard_edge = |blocker: String, blocked: String| {
        if blocker.is_empty() || blocked.is_empty() || blocker == blocked {
            return;
        }
        let blocker_in = candidate_keys.contains(&blocker);
        let blocked_in = candidate_keys.contains(&blocked);
        if blocker_in && blocked_in {
            internal_blocks
                .entry(blocker.clone())
                .or_default()
                .insert(blocked.clone());
            internal_blocked_by
                .entry(blocked)
                .or_default()
                .insert(blocker);
        } else if blocked_in && !suppressed_keys.contains(&blocker) {
            external_blockers
                .entry(blocked)
                .or_default()
                .insert(blocker);
        } else if blocker_in && !suppressed_keys.contains(&blocked) {
            external_blocks
                .entry(blocker)
                .or_default()
                .insert(blocked);
        }
    };

    for key in &candidate_keys {
        let issue = open_by_key[key];
        for rel in &issue.relations {
            let other_key = norm_key(&rel.issue_identifier);
            if other_key.is_empty() || other_key == *key || !is_open_state_type(&rel.issue_state_type) {
                continue;
            }
            match rel.relation_type.trim().to_ascii_lowercase().as_str() {
                "blocks" => {
                    if rel.inverse {
                        add_hard_edge(other_key, key.clone());
                    } else {
                        add_hard_edge(key.clone(), other_key);
                    }
                }
                "blocked_by" => {
                    if rel.inverse {
                        add_hard_edge(key.clone(), other_key);
                    } else {
                        add_hard_edge(other_key, key.clone());
                    }
                }
                "related" => {
                    if candidate_keys.contains(&other_key) {
                        related_adj
                            .entry(key.clone())
                            .or_default()
                            .insert(other_key.clone());
                        related_adj
                            .entry(other_key)
                            .or_default()
                            .insert(key.clone());
                    }
                }
                _ => {}
            }
        }
        for child in &issue.children {
            if is_open_state_type(&child.state_type) {
                let child_key = norm_key(&child.identifier);
                add_hard_edge(child_key, key.clone());
            }
        }
        if let Some(parent) = &issue.parent {
            if is_open_state_type(&parent.state_type) {
                let parent_key = norm_key(&parent.identifier);
                add_hard_edge(key.clone(), parent_key);
            }
        }
    }

    let mut cluster_by_key: HashMap<String, String> = HashMap::new();
    let mut visited_rel: BTreeSet<String> = BTreeSet::new();
    for key in &candidate_keys {
        if visited_rel.contains(key) {
            continue;
        }
        let mut component: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        visited_rel.insert(key.clone());
        queue.push_back(key.clone());
        while let Some(curr) = queue.pop_front() {
            component.insert(curr.clone());
            if let Some(neighbors) = related_adj.get(&curr) {
                for next in neighbors {
                    if visited_rel.insert(next.clone()) {
                        queue.push_back(next.clone());
                    }
                }
            }
        }
        if component.len() >= 2 {
            if let Some(lowest) = component.iter().next() {
                let cluster_id = format!("cluster-{lowest}");
                for member in component {
                    cluster_by_key.insert(member, cluster_id.clone());
                }
            }
        }
    }

    let mut cycle_warnings: BTreeSet<String> = BTreeSet::new();
    while let Some(cycle) = find_cycle(&candidate_keys, &internal_blocks) {
        let len = cycle.len();
        if len == 0 {
            break;
        }
        for node in &cycle {
            cycle_warnings.insert(node.clone());
        }
        let mut best_edge: Option<(String, String)> = None;
        let mut best_score: Option<(u8, String, String)> = None;
        for i in 0..len {
            let u = &cycle[i];
            let v = &cycle[(i + 1) % len];
            let score = (
                priority_rank(open_by_key[u].priority),
                u.clone(),
                v.clone(),
            );
            if best_score.as_ref().is_none_or(|b| score > *b) {
                best_score = Some(score);
                best_edge = Some((u.clone(), v.clone()));
            }
        }
        if let Some((u, v)) = best_edge {
            if let Some(set) = internal_blocks.get_mut(&u) {
                set.remove(&v);
            }
            if let Some(set) = internal_blocked_by.get_mut(&v) {
                set.remove(&u);
            }
        } else {
            break;
        }
    }

    let mut unblock_counts: HashMap<String, usize> = HashMap::new();
    for key in &candidate_keys {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut queue: VecDeque<String> = VecDeque::new();
        if let Some(direct) = internal_blocks.get(key) {
            for next in direct {
                if seen.insert(next.clone()) {
                    queue.push_back(next.clone());
                }
            }
        }
        while let Some(curr) = queue.pop_front() {
            if let Some(downstream) = internal_blocks.get(&curr) {
                for next in downstream {
                    if next != key && seen.insert(next.clone()) {
                        queue.push_back(next.clone());
                    }
                }
            }
        }
        unblock_counts.insert(key.clone(), seen.len());
    }

    let mut readiness_map: BTreeMap<String, TicketReadiness> = BTreeMap::new();
    for key in &candidate_keys {
        let held = active_norm.contains_key(key);
        let has_external_untracked = external_blockers
            .get(key)
            .is_some_and(|set| set.iter().any(|b| !active_norm.contains_key(b)));
        let has_any_blocker = internal_blocked_by
            .get(key)
            .is_some_and(|set| !set.is_empty())
            || external_blockers
                .get(key)
                .is_some_and(|set| !set.is_empty());
        let readiness = if held {
            TicketReadiness::Held
        } else if has_external_untracked {
            TicketReadiness::BlockedInLinear
        } else if has_any_blocker {
            TicketReadiness::Staged
        } else {
            TicketReadiness::Ready
        };
        readiness_map.insert(key.clone(), readiness);
    }

    let mut wave_memo: HashMap<String, usize> = HashMap::new();
    let mut candidates: Vec<TicketWaveCandidate> = candidate_keys
        .iter()
        .map(|key| {
            let issue = open_by_key[key];
            let (target_project_id, target_project_name) = map_target_project(issue, projects);
            let wave = compute_wave(key, &readiness_map, &internal_blocked_by, &mut wave_memo);
            let mut blocked_by_set: BTreeSet<String> = internal_blocked_by
                .get(key)
                .cloned()
                .unwrap_or_default();
            if let Some(ext) = external_blockers.get(key) {
                blocked_by_set.extend(ext.iter().cloned());
            }
            let mut blocks_set: BTreeSet<String> = internal_blocks
                .get(key)
                .cloned()
                .unwrap_or_default();
            if let Some(ext) = external_blocks.get(key) {
                blocks_set.extend(ext.iter().cloned());
            }
            let related_keys: Vec<String> = related_adj
                .get(key)
                .map(|s| s.iter().cloned().collect())
                .unwrap_or_default();
            let active_thread_ids = active_norm.get(key).cloned().unwrap_or_default();
            TicketWaveCandidate {
                identifier: issue.identifier.clone(),
                id: issue.id.clone(),
                title: issue.title.clone(),
                url: issue.url.clone(),
                priority: issue.priority as i64,
                priority_label: issue.priority_label.clone(),
                state_name: issue.state.name.clone(),
                state_type: issue.state.state_type.clone(),
                team_key: issue.team_key.clone(),
                project_name: issue.project.as_ref().map(|p| p.name.clone()),
                target_project_id,
                target_project_name,
                wave,
                readiness: readiness_map[key],
                unblock_count: unblock_counts.get(key).copied().unwrap_or(0),
                blocked_by_keys: blocked_by_set.into_iter().collect(),
                blocks_keys: blocks_set.into_iter().collect(),
                related_keys,
                related_cluster_id: cluster_by_key.get(key).cloned(),
                cycle_warning: cycle_warnings.contains(key),
                active_thread_ids,
                updated_at: issue.updated_at.clone(),
            }
        })
        .collect();

    candidates.sort_by(|a, b| {
        readiness_bucket(a.readiness)
            .cmp(&readiness_bucket(b.readiness))
            .then_with(|| a.wave.cmp(&b.wave))
            .then_with(|| b.unblock_count.cmp(&a.unblock_count))
            .then_with(|| priority_rank(a.priority as u8).cmp(&priority_rank(b.priority as u8)))
            .then_with(|| state_rank(&a.state_type).cmp(&state_rank(&b.state_type)))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.identifier.cmp(&b.identifier))
    });

    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::external::{
        LinearIssueParentRef, LinearIssueProject, LinearIssueRelation, LinearIssueState,
    };

    fn make_issue(
        identifier: &str,
        priority: u8,
        state_type: &str,
        team_key: &str,
        updated_at: &str,
    ) -> LinearAssignedIssue {
        LinearAssignedIssue {
            id: format!("id-{identifier}"),
            identifier: identifier.to_string(),
            title: format!("Title {identifier}"),
            url: format!("https://linear.app/test/issue/{identifier}"),
            updated_at: updated_at.to_string(),
            priority,
            priority_label: match priority {
                1 => "Urgent",
                2 => "High",
                3 => "Medium",
                4 => "Low",
                _ => "No priority",
            }
            .to_string(),
            state: LinearIssueState {
                name: state_type.to_string(),
                state_type: state_type.to_string(),
                position: 1.0,
                color: "#fff".to_string(),
            },
            team_key: team_key.to_string(),
            assignee: None,
            project: None,
            labels: Vec::new(),
            relations: Vec::new(),
            parent: None,
            children: Vec::new(),
        }
    }

    fn make_rel(
        relation_type: &str,
        other_id: &str,
        state_type: &str,
        inverse: bool,
    ) -> LinearIssueRelation {
        LinearIssueRelation {
            id: format!("rel-{relation_type}-{other_id}"),
            relation_type: relation_type.to_string(),
            issue_id: format!("id-{other_id}"),
            issue_identifier: other_id.to_string(),
            issue_title: format!("Title {other_id}"),
            issue_state_name: state_type.to_string(),
            issue_state_type: state_type.to_string(),
            inverse,
        }
    }

    fn make_ref(identifier: &str, state_type: &str) -> LinearIssueParentRef {
        LinearIssueParentRef {
            id: format!("id-{identifier}"),
            identifier: identifier.to_string(),
            title: format!("Title {identifier}"),
            state_name: state_type.to_string(),
            state_type: state_type.to_string(),
        }
    }

    fn make_project(
        id: &str,
        name: &str,
        team_keys: Vec<&str>,
        proj_ids: Vec<&str>,
    ) -> Project {
        Project {
            id: id.to_string(),
            name: name.to_string(),
            description: String::new(),
            path: "/tmp".to_string(),
            color: "#000".to_string(),
            ticket_prefix: String::new(),
            default_branch: None,
            default_use_worktree: true,
            auto_push_on_merge: true,
            linear_team_keys: team_keys.into_iter().map(str::to_string).collect(),
            linear_project_ids: proj_ids.into_iter().map(str::to_string).collect(),
            run_commands: Vec::new(),
            created_at: String::new(),
            updated_at: String::new(),
            default_node_id: None,
        }
    }

    #[test]
    fn builds_dag_waves_and_ignores_closed_and_duplicates() {
        let mut a = make_issue("ENG-1", 2, "started", "ENG", "2026-04-01T00:00:00Z");
        a.relations.push(make_rel("blocks", "ENG-2", "unstarted", false));
        let mut b = make_issue("ENG-2", 2, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        b.relations.push(make_rel("blocks", "ENG-3", "unstarted", false));
        let mut c = make_issue("ENG-3", 1, "backlog", "ENG", "2026-04-01T00:00:00Z");
        c.relations.push(make_rel("blocks", "ENG-2", "unstarted", true));
        let done = make_issue("ENG-4", 1, "completed", "ENG", "2026-04-01T00:00:00Z");
        let mut dup = make_issue("ENG-5", 1, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        dup.relations.push(make_rel("duplicate", "ENG-1", "started", false));
        let mut closed_blocker = make_issue("ENG-6", 3, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        closed_blocker.relations.push(make_rel("blocks", "ENG-4", "completed", true));

        let waves = build_ticket_waves(
            &[a, b, c, done, dup, closed_blocker],
            &[],
            &HashMap::new(),
        );
        let by_id: HashMap<&str, &TicketWaveCandidate> =
            waves.iter().map(|w| (w.identifier.as_str(), w)).collect();
        assert_eq!(by_id.len(), 4);
        assert!(!by_id.contains_key("ENG-4"));
        assert!(!by_id.contains_key("ENG-5"));
        assert_eq!(by_id["ENG-1"].readiness, TicketReadiness::Ready);
        assert_eq!(by_id["ENG-1"].wave, 0);
        assert_eq!(by_id["ENG-1"].unblock_count, 2);
        assert_eq!(by_id["ENG-2"].readiness, TicketReadiness::Staged);
        assert_eq!(by_id["ENG-2"].wave, 1);
        assert_eq!(by_id["ENG-2"].unblock_count, 1);
        assert_eq!(by_id["ENG-3"].readiness, TicketReadiness::Staged);
        assert_eq!(by_id["ENG-3"].wave, 2);
        assert_eq!(by_id["ENG-6"].readiness, TicketReadiness::Ready);
        assert_eq!(by_id["ENG-6"].wave, 0);
    }

    #[test]
    fn supports_inverse_relations_and_parent_children_leaf_first() {
        let mut parent = make_issue("ENG-10", 1, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        parent.children.push(make_ref("ENG-11", "unstarted"));
        parent.children.push(make_ref("ENG-12", "completed"));
        let mut child = make_issue("ENG-11", 3, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        child.parent = Some(make_ref("ENG-10", "unstarted"));
        child.relations.push(make_rel("blocks", "ENG-13", "started", true));
        let blocker = make_issue("ENG-13", 2, "started", "ENG", "2026-04-01T00:00:00Z");

        let waves = build_ticket_waves(&[parent, child, blocker], &[], &HashMap::new());
        let by_id: HashMap<&str, &TicketWaveCandidate> =
            waves.iter().map(|w| (w.identifier.as_str(), w)).collect();
        assert_eq!(by_id["ENG-13"].wave, 0);
        assert_eq!(by_id["ENG-13"].readiness, TicketReadiness::Ready);
        assert_eq!(by_id["ENG-11"].wave, 1);
        assert_eq!(by_id["ENG-11"].blocked_by_keys, vec!["ENG-13"]);
        assert_eq!(by_id["ENG-10"].wave, 2);
        assert_eq!(by_id["ENG-10"].blocked_by_keys, vec!["ENG-11"]);
        assert_eq!(by_id["ENG-13"].unblock_count, 2);
    }

    #[test]
    fn breaks_cycles_deterministically_by_priority_then_lex_key() {
        let mut a = make_issue("ENG-1", 1, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        a.relations.push(make_rel("blocks", "ENG-2", "unstarted", false));
        let mut b = make_issue("ENG-2", 3, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        b.relations.push(make_rel("blocks", "ENG-1", "unstarted", false));

        let waves = build_ticket_waves(&[a, b], &[], &HashMap::new());
        let by_id: HashMap<&str, &TicketWaveCandidate> =
            waves.iter().map(|w| (w.identifier.as_str(), w)).collect();
        assert!(by_id["ENG-1"].cycle_warning);
        assert!(by_id["ENG-2"].cycle_warning);
        assert_eq!(by_id["ENG-1"].readiness, TicketReadiness::Ready);
        assert_eq!(by_id["ENG-1"].wave, 0);
        assert_eq!(by_id["ENG-2"].readiness, TicketReadiness::Staged);
        assert_eq!(by_id["ENG-2"].wave, 1);
    }

    #[test]
    fn handles_external_blockers_held_keys_and_related_clusters() {
        let mut blocked_ext = make_issue("ENG-20", 1, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        blocked_ext.relations.push(make_rel("blocks", "OPS-9", "started", true));
        let mut staged_ext_active = make_issue("ENG-21", 2, "unstarted", "ENG", "2026-04-01T00:00:00Z");
        staged_ext_active.relations.push(make_rel("blocked_by", "OPS-1", "started", false));
        let mut held = make_issue("ENG-22", 1, "started", "ENG", "2026-04-01T00:00:00Z");
        held.relations.push(make_rel("related", "ENG-23", "unstarted", false));
        let rel_peer = make_issue("ENG-23", 4, "unstarted", "ENG", "2026-04-01T00:00:00Z");

        let mut active = HashMap::new();
        active.insert("eng-22".to_string(), vec!["task-22".to_string()]);
        active.insert("OPS-1".to_string(), vec!["task-ops-1".to_string()]);

        let waves = build_ticket_waves(
            &[blocked_ext, staged_ext_active, held, rel_peer],
            &[],
            &active,
        );
        let by_id: HashMap<&str, &TicketWaveCandidate> =
            waves.iter().map(|w| (w.identifier.as_str(), w)).collect();

        assert_eq!(by_id["ENG-20"].readiness, TicketReadiness::BlockedInLinear);
        assert_eq!(by_id["ENG-21"].readiness, TicketReadiness::Staged);
        assert_eq!(by_id["ENG-21"].wave, 1);
        assert_eq!(by_id["ENG-22"].readiness, TicketReadiness::Held);
        assert_eq!(by_id["ENG-22"].active_thread_ids, vec!["task-22"]);
        assert_eq!(by_id["ENG-22"].related_cluster_id.as_deref(), Some("cluster-ENG-22"));
        assert_eq!(by_id["ENG-23"].related_cluster_id.as_deref(), Some("cluster-ENG-22"));
        assert_eq!(by_id["ENG-23"].related_keys, vec!["ENG-22"]);

        let order: Vec<&str> = waves.iter().map(|w| w.identifier.as_str()).collect();
        assert_eq!(order, vec!["ENG-23", "ENG-21", "ENG-22", "ENG-20"]);
    }

    #[test]
    fn sorts_by_fanout_then_priority_and_maps_projects() {
        let mut high_fanout = make_issue("ENG-30", 3, "backlog", "ENG", "2026-04-01T00:00:00Z");
        high_fanout.relations.push(make_rel("blocks", "ENG-32", "unstarted", false));
        high_fanout.project = Some(LinearIssueProject {
            id: "lin-proj-a".to_string(),
            name: "Alpha".to_string(),
            initiatives: Vec::new(),
        });
        let urgent_leaf = make_issue("OPS-31", 1, "started", "OPS", "2026-04-01T00:00:00Z");
        let downstream = make_issue("ENG-32", 2, "unstarted", "ENG", "2026-04-01T00:00:00Z");

        let proj_by_id = make_project("p-id", "By Linear Project", vec![], vec!["lin-proj-a"]);
        let proj_by_team = make_project("p-team", "By Team", vec!["ops"], vec![]);

        let waves = build_ticket_waves(
            &[urgent_leaf, high_fanout, downstream],
            &[proj_by_id, proj_by_team],
            &HashMap::new(),
        );
        let order: Vec<&str> = waves.iter().map(|w| w.identifier.as_str()).collect();
        assert_eq!(order, vec!["ENG-30", "OPS-31", "ENG-32"]);
        assert_eq!(waves[0].target_project_id.as_deref(), Some("p-id"));
        assert_eq!(waves[0].target_project_name.as_deref(), Some("By Linear Project"));
        assert_eq!(waves[1].target_project_id.as_deref(), Some("p-team"));
        assert_eq!(waves[1].target_project_name.as_deref(), Some("By Team"));
        assert_eq!(waves[2].target_project_id, None);
    }
}
