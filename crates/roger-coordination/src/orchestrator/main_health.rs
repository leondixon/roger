use super::merging::canonical_repo_lock_key;
use super::routes::discard_unstarted_task;
use super::runner::promote_task_worktree;
use super::store::{self, CreateOrchTaskParams};
use super::ticket_manager;
use super::types::{OrchEvent, OrchTask, OrchTaskStatus};
use super::work_types::resolve_work_type_routing;
use crate::state::AppState;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;
use tokio::sync::Mutex;

pub(crate) const WORK_KEY_PREFIX: &str = "main-health/";

static REPORT_STATE: LazyLock<Mutex<HashMap<String, BTreeSet<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn work_key_for_repo(repo_dir: &Path) -> String {
    format!("{WORK_KEY_PREFIX}{}", canonical_repo_lock_key(repo_dir))
}

pub(crate) fn is_main_health_task(task: &OrchTask) -> bool {
    task.work_key
        .as_deref()
        .is_some_and(|key| key.starts_with(WORK_KEY_PREFIX))
}

fn is_open(task: &OrchTask) -> bool {
    task.status != OrchTaskStatus::Cancelled
        && task.merged_at.is_none()
        && task.acknowledged_at.is_none()
}

fn format_test_list(tests: &[String]) -> String {
    tests
        .iter()
        .map(|name| format!("- `{name}`"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn initial_prompt(base_branch: &str, base_sha: &str, tests: &[String]) -> String {
    let short_sha = &base_sha[..base_sha.len().min(8)];
    let list = format_test_list(tests);
    format!(
        "`{base_branch}` ({short_sha}) has pre-existing failing tests blocking clean branches:\n\n\
        {list}\n\n\
        1. Reproduce and fix the root cause of these failing tests on `{base_branch}`.\n\
        2. Do not delete, skip, or weaken tests to make them pass.\n\
        3. Commit your fix and call `task_complete`. This thread has a fast-lane build slot and can merge as soon as it removes at least one baseline failure without adding new ones."
    )
}

fn followup_prompt(base_branch: &str, base_sha: &str, new_tests: &[String]) -> String {
    let short_sha = &base_sha[..base_sha.len().min(8)];
    let list = format_test_list(new_tests);
    format!(
        "Additional pre-existing failing tests were detected on `{base_branch}` ({short_sha}):\n\n\
        {list}"
    )
}

pub(crate) async fn report(
    state: &AppState,
    source_task: &OrchTask,
    repo_dir: &Path,
    base_branch: &str,
    base_sha: &str,
    failing_tests: &[String],
) -> Option<String> {
    if failing_tests.is_empty() || is_main_health_task(source_task) {
        return None;
    }

    let mut reported_by_task = REPORT_STATE.lock().await;
    let work_key = work_key_for_repo(repo_dir);
    let existing = store::list_tasks_by_work_key_prefix(&state.db, WORK_KEY_PREFIX)
        .ok()
        .and_then(|tasks| {
            tasks
                .into_iter()
                .find(|t| t.work_key.as_deref() == Some(work_key.as_str()) && is_open(t))
        });

    if let Some(open) = existing {
        let seen = reported_by_task.entry(open.id.clone()).or_default();
        let new_tests: Vec<String> = failing_tests
            .iter()
            .filter(|name| seen.insert((*name).clone()))
            .cloned()
            .collect();
        if !new_tests.is_empty() {
            let prompt = followup_prompt(base_branch, base_sha, &new_tests);
            if let Err(e) =
                ticket_manager::send_message(state, &open.id, prompt, Vec::new()).await
            {
                eprintln!(
                    "[main_health] could not append failures to {}: {e}",
                    open.id
                );
            }
        }
        return Some(open.id);
    }

    let unique_tests: Vec<String> = failing_tests
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let count = unique_tests.len();
    let noun = if count == 1 { "test" } else { "tests" };
    let title = format!("Fix {count} failing {noun} on {base_branch}");
    let goal = format!(
        "Fix pre-existing failing tests on `{base_branch}` so the merge queue stays green."
    );
    let resolved = resolve_work_type_routing(
        &state.db,
        Some("bug_fix"),
        false,
        None,
        None,
        None,
        None,
        "bug_fix",
    )
    .ok();
    let (agent_id, model, work_type, routing_slot, base_routing_slot, slot_escalation_reason) =
        match resolved {
            Some(r) => (
                r.agent_id,
                r.model,
                Some(r.work_type),
                Some(r.slot),
                Some(r.base_slot),
                r.escalation_reason,
            ),
            None => (
                String::new(),
                String::new(),
                Some("bug_fix".to_string()),
                None,
                None,
                None,
            ),
        };

    let created = match store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title,
            goal,
            project_id: source_task.project_id.clone(),
            repo_id: source_task.repo_id.clone(),
            base_branch: Some(base_branch.to_string()),
            agent_id,
            model,
            work_type,
            routing_slot,
            base_routing_slot,
            slot_escalation_reason,
            work_key: Some(work_key),
            source_task_ids: vec![source_task.id.clone()],
            ..Default::default()
        },
    ) {
        Ok(task) => task,
        Err(e) => {
            eprintln!("[main_health] could not create Fix {base_branch} task: {e}");
            return None;
        }
    };

    let created = match promote_task_worktree(state, &created.id, None, None).await {
        Ok(promoted) => promoted.task,
        Err(e) => {
            eprintln!(
                "[main_health] could not create worktree for {}: {e}",
                created.id
            );
            let _ = store::delete_task(&state.db, &created.id);
            return None;
        }
    };

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: created.clone(),
        },
    );

    reported_by_task.insert(
        created.id.clone(),
        unique_tests.iter().cloned().collect(),
    );

    let prompt = initial_prompt(base_branch, base_sha, &unique_tests);
    if let Err(e) = ticket_manager::send_message(state, &created.id, prompt, Vec::new()).await {
        eprintln!("[main_health] could not start {}: {e}", created.id);
        discard_unstarted_task(state, &created.id).await;
        reported_by_task.remove(&created.id);
        return None;
    }

    Some(created.id)
}
