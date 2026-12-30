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
                "related"
                    if candidate_keys.contains(&other_key) => {
                        related_adj
                            .entry(key.clone())
                            .or_default()
                            .insert(other_key.clone());
                        related_adj
                            .entry(other_key)
                            .or_default()
                            .insert(key.clone());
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
