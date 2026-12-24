use super::blockers;
use super::store;
use super::types::{OrchEvent, OrchTask, OrchTaskStatus};
use super::waits;
use crate::coordination::work::extract_linear_keys;
use crate::http::AppState;
use crate::integrations::external::{ExternalIntegrations, LinearIssue};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedLinearBlockers {
    pub thread_ids: Vec<String>,
    pub linear_blockers: Vec<(String, String)>,
    pub blocker_keys: Vec<String>,
}

impl ResolvedLinearBlockers {
    pub fn is_empty(&self) -> bool {
        self.thread_ids.is_empty() && self.linear_blockers.is_empty()
    }
}

pub fn linear_work_key(work_key: Option<&str>) -> Option<String> {
    let trimmed = work_key?.trim();
    if trimmed.is_empty() || trimmed.contains('/') {
        return None;
    }
    let keys = extract_linear_keys(trimmed);
    if keys.len() == 1 && keys[0].eq_ignore_ascii_case(trimmed) {
        Some(keys[0].to_ascii_uppercase())
    } else {
        None
    }
}

pub fn is_open_linear_state_type(state_type: &str) -> bool {
    !matches!(
        state_type.trim().to_ascii_lowercase().as_str(),
        "completed" | "canceled" | "cancelled" | "duplicate"
    )
}

pub fn outcome_for_closed_state_type(state_type: &str) -> &'static str {
    if state_type.trim().eq_ignore_ascii_case("completed") {
        "completed"
    } else {
        "canceled"
    }
}

pub fn extract_unresolved_blockers(issue: &LinearIssue) -> Vec<(String, String)> {
    let self_key = issue.identifier.trim().to_ascii_uppercase();
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    for rel in &issue.relations {
        let rel_type = rel.relation_type.trim().to_ascii_lowercase();
        let is_blocker =
            (rel_type == "blocks" && rel.inverse) || (rel_type == "blocked_by" && !rel.inverse);
        if !is_blocker {
            continue;
        }
        let other = rel.issue_identifier.trim().to_ascii_uppercase();
        if other.is_empty() || other == self_key || !is_open_linear_state_type(&rel.issue_state_type)
        {
            continue;
        }
        let title = rel.issue_title.trim();
        let display = if title.is_empty() {
            other.clone()
        } else {
            format!("{other}: {title}")
        };
        map.entry(other).or_insert(display);
    }
    map.into_iter().collect()
}

pub fn format_block_note(resolved: &ResolvedLinearBlockers) -> Option<String> {
    if resolved.blocker_keys.is_empty() {
        return None;
    }
    Some(format!(
        "Linear dependency: waits for {}",
        resolved.blocker_keys.join(", ")
    ))
}

async fn is_usable_blocker_thread(state: &AppState, task: &OrchTask, self_key: &str) -> bool {
    if task.status == OrchTaskStatus::Shipping || task.merge_in_progress || task.settled_as().is_some()
    {
        return false;
    }
    if task
        .work_key
        .as_deref()
        .is_some_and(|k| k.trim().eq_ignore_ascii_case(self_key))
    {
        return false;
    }
    !state.orchestrator.is_merge_active(&task.id).await
}

pub async fn resolve_work_key_blockers(
    state: &AppState,
    work_key: &str,
    batch_created: Option<&HashMap<String, String>>,
) -> ResolvedLinearBlockers {
    let Some(upper_key) = linear_work_key(Some(work_key)) else {
        return ResolvedLinearBlockers::default();
    };
    let settings = state.db.get_settings().unwrap_or_default();
    if ExternalIntegrations::linear_api_key(&settings).is_none() {
        return ResolvedLinearBlockers::default();
    }
    let issues = match state
        .external
        .get_linear_issues_by_identifier(std::slice::from_ref(&upper_key), &settings)
        .await
    {
        Ok(items) => items,
        Err(err) => {
            eprintln!(
                "[linear_blockers] failed to resolve blockers for {upper_key}: {}",
                err.message
            );
            return ResolvedLinearBlockers::default();
        }
    };
    let Some(issue) = issues
        .iter()
        .find(|i| i.identifier.trim().eq_ignore_ascii_case(&upper_key))
    else {
        return ResolvedLinearBlockers::default();
    };
    let unresolved = extract_unresolved_blockers(issue);
    if unresolved.is_empty() {
        return ResolvedLinearBlockers::default();
    }

    let active_tasks = store::list_active_assignments(&state.db).unwrap_or_default();
    let mut resolved = ResolvedLinearBlockers::default();

    for (dep_key, dep_title) in unresolved {
        let mut matched_thread_id: Option<String> = None;

        if let Some(batch_id) = batch_created.and_then(|m| m.get(&dep_key)) {
            if let Ok(Some(task)) = store::get_task(&state.db, batch_id) {
                if is_usable_blocker_thread(state, &task, &upper_key).await {
                    matched_thread_id = Some(task.id);
                }
            }
        }

        if matched_thread_id.is_none() {
            for task in &active_tasks {
                if task
                    .work_key
                    .as_deref()
                    .is_some_and(|k| k.trim().eq_ignore_ascii_case(&dep_key))
                    && is_usable_blocker_thread(state, task, &upper_key).await
                {
                    matched_thread_id = Some(task.id.clone());
                    break;
                }
            }
        }

        if let Some(tid) = matched_thread_id {
            if !resolved.thread_ids.contains(&tid) {
                resolved.thread_ids.push(tid);
            }
        } else if !resolved.linear_blockers.iter().any(|(k, _)| k == &dep_key) {
            resolved.linear_blockers.push((dep_key.clone(), dep_title));
        }

        if !resolved.blocker_keys.contains(&dep_key) {
            resolved.blocker_keys.push(dep_key);
        }
    }

    resolved
}

pub async fn apply_initial_holds(
    state: &AppState,
    task_id: &str,
    prompt: &str,
    thread_ids: &[String],
    linear_blockers: &[(String, String)],
    note: Option<&str>,
) -> Result<OrchTask, String> {
    store::hold_prompt(&state.db, task_id, prompt)?;
    if !thread_ids.is_empty() {
        blockers::block(state, task_id, thread_ids, note)
            .await
            .map_err(|(_, e)| e)?;
    }
    if !linear_blockers.is_empty() {
        let linear_note = if thread_ids.is_empty() { note } else { None };
        blockers::block_linear(state, task_id, linear_blockers, linear_note)
            .await
            .map_err(|(_, e)| e)?;
    }
    store::get_task(&state.db, task_id)?.ok_or_else(|| format!("Task '{task_id}' not found"))
}

pub async fn recheck_after_cancel(state: &AppState, waiter_ids: &[String]) {
    for waiter_id in waiter_ids {
        let task = match store::get_task(&state.db, waiter_id) {
            Ok(Some(t)) => t,
            _ => continue,
        };
        if task.is_blocked() || task.status == OrchTaskStatus::Failed || task.settled_as().is_some()
        {
            continue;
        }
        let Some(waiter_key) = linear_work_key(task.work_key.as_deref()) else {
            blockers::release(state, waiter_id);
            continue;
        };
        let resolved = resolve_work_key_blockers(state, &waiter_key, None).await;
        if resolved.is_empty() {
            blockers::release(state, waiter_id);
            continue;
        }
        let note = format_block_note(&resolved);
        let mut held = false;
        if !resolved.thread_ids.is_empty() {
            if blockers::block(state, waiter_id, &resolved.thread_ids, note.as_deref())
                .await
                .is_ok()
            {
                held = true;
            }
        }
        if !resolved.linear_blockers.is_empty() {
            let linear_note = if resolved.thread_ids.is_empty() {
                note.as_deref()
            } else {
                None
            };
            if blockers::block_linear(state, waiter_id, &resolved.linear_blockers, linear_note)
                .await
                .is_ok()
            {
                held = true;
            }
        }
        if !held {
            blockers::release(state, waiter_id);
        }
    }
}

pub async fn sweep_linear_waits(state: &AppState) {
    let open = match waits::open_linear_waits(&state.db) {
        Ok(items) if !items.is_empty() => items,
        Ok(_) => return,
        Err(e) => {
            eprintln!("[linear_blockers] cannot read open linear waits: {e}");
            return;
        }
    };
    let settings = state.db.get_settings().unwrap_or_default();
    if ExternalIntegrations::linear_api_key(&settings).is_none() {
        return;
    }

    let mut keys_set: HashSet<String> = HashSet::new();
    let mut task_work_keys: HashMap<String, String> = HashMap::new();
    for wait in &open {
        let dep_key = wait.waits_for_id.trim().to_ascii_uppercase();
        if !dep_key.is_empty() {
            keys_set.insert(dep_key);
        }
        if !task_work_keys.contains_key(&wait.task_id) {
            if let Ok(Some(task)) = store::get_task(&state.db, &wait.task_id) {
                if let Some(wk) = linear_work_key(task.work_key.as_deref()) {
                    keys_set.insert(wk.clone());
                    task_work_keys.insert(wait.task_id.clone(), wk);
                }
            }
        }
    }

    let mut keys: Vec<String> = keys_set.into_iter().collect();
    keys.sort();
    let mut fetched: HashMap<String, LinearIssue> = HashMap::new();
    for chunk in keys.chunks(50) {
        match state
            .external
            .get_linear_issues_by_identifier(chunk, &settings)
            .await
        {
            Ok(issues) => {
                for issue in issues {
                    let key = issue.identifier.trim().to_ascii_uppercase();
                    if !key.is_empty() {
                        fetched.insert(key, issue);
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "[linear_blockers] sweep fetch failed for {} issues: {}",
                    chunk.len(),
                    err.message
                );
            }
        }
    }

    let mut remaining_blockers: HashMap<String, HashSet<String>> = HashMap::new();
    for wk in task_work_keys.values() {
        if let Some(issue) = fetched.get(wk) {
            let set: HashSet<String> = extract_unresolved_blockers(issue)
                .into_iter()
                .map(|(k, _)| k)
                .collect();
            remaining_blockers.insert(wk.clone(), set);
        }
    }

    let mut affected: HashSet<String> = HashSet::new();
    let mut freed: HashSet<String> = HashSet::new();
    for wait in open {
        let dep_key = wait.waits_for_id.trim().to_ascii_uppercase();
        let closed_outcome = fetched
            .get(&dep_key)
            .and_then(|issue| issue.status_type.as_deref())
            .filter(|st| !st.trim().is_empty() && !is_open_linear_state_type(st))
            .map(outcome_for_closed_state_type);
        let removed = if closed_outcome.is_none() {
            task_work_keys
                .get(&wait.task_id)
                .and_then(|wk| remaining_blockers.get(wk))
                .is_some_and(|set| !set.contains(&dep_key))
        } else {
            false
        };
        let Some(outcome) = closed_outcome.or(removed.then_some("removed")) else {
            continue;
        };
        match waits::release_linear_wait(&state.db, &wait.task_id, &dep_key, outcome) {
            Ok(is_free) => {
                affected.insert(wait.task_id.clone());
                if is_free {
                    freed.insert(wait.task_id.clone());
                }
            }
            Err(e) => {
                eprintln!(
                    "[linear_blockers] cannot release wait {} -> {dep_key}: {e}",
                    wait.task_id
                );
            }
        }
    }

    for task_id in affected {
        if let Ok(Some(task)) = store::get_task(&state.db, &task_id) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task });
        }
    }
    for task_id in freed {
        blockers::release(state, &task_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::integrations::external::LinearIssueRelation;

    fn sample_issue(identifier: &str, relations: Vec<LinearIssueRelation>) -> LinearIssue {
        LinearIssue {
            id: format!("id-{identifier}"),
            identifier: identifier.to_string(),
            title: format!("Title {identifier}"),
            description: String::new(),
            status: "Todo".to_string(),
            priority: "None".to_string(),
            assignee: "Unassigned".to_string(),
            assignee_id: None,
            assignee_email: None,
            labels: Vec::new(),
            url: String::new(),
            comments: Vec::new(),
            updated_at: String::new(),
            status_type: Some("unstarted".to_string()),
            status_color: None,
            relations,
        }
    }

    fn relation(rel_type: &str, identifier: &str, title: &str, state_type: &str, inverse: bool) -> LinearIssueRelation {
        LinearIssueRelation {
            id: format!("rel-{rel_type}-{identifier}-{inverse}"),
            relation_type: rel_type.to_string(),
            issue_id: format!("id-{identifier}"),
            issue_identifier: identifier.to_string(),
            issue_title: title.to_string(),
            issue_state_name: state_type.to_string(),
            issue_state_type: state_type.to_string(),
            inverse,
        }
    }

    #[test]
    fn open_state_type_classification() {
        assert!(is_open_linear_state_type("triage"));
        assert!(is_open_linear_state_type("backlog"));
        assert!(is_open_linear_state_type("unstarted"));
        assert!(is_open_linear_state_type("started"));
        assert!(is_open_linear_state_type(""));
        assert!(!is_open_linear_state_type("completed"));
        assert!(!is_open_linear_state_type("Completed"));
        assert!(!is_open_linear_state_type("canceled"));
        assert!(!is_open_linear_state_type("cancelled"));
        assert!(!is_open_linear_state_type("duplicate"));
    }

    #[test]
    fn extract_unresolved_blockers_filters_and_sorts() {
        let issue = sample_issue(
            "ENG-10",
            vec![
                relation("blocks", "eng-5", "Auth API", "started", true),
                relation("blocked_by", "ENG-2", "", "unstarted", false),
                relation("blocks", "ENG-5", "Auth API", "started", true),
                relation("blocks", "ENG-11", "Downstream", "started", false),
                relation("blocked_by", "ENG-12", "Inverse blocked_by", "started", true),
                relation("blocks", "ENG-10", "Self", "started", true),
                relation("blocks", "ENG-3", "Done dep", "completed", true),
                relation("blocks", "ENG-4", "Canceled dep", "canceled", true),
                relation("blocks", "ENG-6", "Dup dep", "duplicate", true),
                relation("blocks", "   ", "Empty key", "started", true),
                relation("related", "ENG-7", "Related", "started", true),
            ],
        );

        let blockers = extract_unresolved_blockers(&issue);
        assert_eq!(
            blockers,
            vec![
                ("ENG-2".to_string(), "ENG-2".to_string()),
                ("ENG-5".to_string(), "ENG-5: Auth API".to_string()),
            ]
        );
    }

    #[test]
    fn linear_work_key_accepts_only_pure_keys() {
        assert_eq!(linear_work_key(Some("eng-123")), Some("ENG-123".to_string()));
        assert_eq!(linear_work_key(Some(" PRD-42 ")), Some("PRD-42".to_string()));
        assert_eq!(linear_work_key(Some("otask_1/action-1")), None);
        assert_eq!(linear_work_key(Some("fix ENG-123")), None);
        assert_eq!(linear_work_key(Some("")), None);
        assert_eq!(linear_work_key(None), None);
    }
}
