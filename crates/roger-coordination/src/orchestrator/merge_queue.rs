use super::merging::{
    canonical_repo_lock_key, resolve_task_primary_repo_dir, run_one_queued_merge,
};
use super::store;
use super::types::{OrchTask, OrchTaskStatus};
use crate::state::AppState;
use chrono::{DateTime, Utc};
use roger_protocol::MERGE_PRIORITY_MAIN_FIX;
use std::cmp::Reverse;

const MAX_WAIT_AGING_MINUTES: usize = 10;

fn queued_epoch_secs(task: &OrchTask) -> i64 {
    let raw = task
        .merge_queued_at
        .as_deref()
        .unwrap_or(&task.updated_at);
    DateTime::parse_from_rfc3339(raw)
        .map(|dt| dt.timestamp())
        .unwrap_or(0)
}

fn effective_rank(task: &OrchTask, now_epoch_secs: i64) -> usize {
    let crate_count = task.merge_check.as_ref().map_or(0, |c| c.crates.len());
    let waited_secs = (now_epoch_secs - queued_epoch_secs(task)).max(0);
    let waited_minutes = (waited_secs / 60) as usize;
    crate_count.saturating_sub(waited_minutes.min(MAX_WAIT_AGING_MINUTES))
}

pub fn sort_queued_merges(tasks: &mut [OrchTask], now_epoch_secs: i64) {
    tasks.sort_by(|a, b| {
        let key_a = (
            Reverse(a.merge_priority),
            effective_rank(a, now_epoch_secs),
            a.merge_queued_at.as_deref().unwrap_or(&a.updated_at),
            a.id.as_str(),
        );
        let key_b = (
            Reverse(b.merge_priority),
            effective_rank(b, now_epoch_secs),
            b.merge_queued_at.as_deref().unwrap_or(&b.updated_at),
            b.id.as_str(),
        );
        key_a.cmp(&key_b)
    });
}

async fn queued_tasks_for_repo(
    state: &AppState,
    repo_key: &str,
    trigger_task_id: Option<&str>,
) -> Vec<OrchTask> {
    let Ok(tasks) = store::list_tasks_here(&state.db) else {
        return Vec::new();
    };
    let mut matching = Vec::new();
    for task in tasks {
        if !task.merge_queued {
            continue;
        }
        let is_trigger = trigger_task_id.is_some_and(|id| id == task.id);
        if task.status != OrchTaskStatus::Shipping && !is_trigger {
            continue;
        }
        if state.orchestrator.has_queued_merge_runner(&task.id).await
            || state.orchestrator.is_task_active(&task.id).await
        {
            continue;
        }
        let Some(repo_dir) = resolve_task_primary_repo_dir(state, &task) else {
            continue;
        };
        if canonical_repo_lock_key(&repo_dir) == repo_key {
            matching.push(task);
        }
    }
    let now = Utc::now().timestamp();
    sort_queued_merges(&mut matching, now);
    matching
}

pub(super) async fn wake_repo_scheduler(state: AppState, task_id: String) {
    let Some(task) = store::get_task(&state.db, &task_id).ok().flatten() else {
        return;
    };
    if !task.merge_queued {
        return;
    }
    let Some(repo_dir) = resolve_task_primary_repo_dir(&state, &task) else {
        if state
            .orchestrator
            .try_claim_queued_merge_runner(&task_id)
            .await
        {
            tokio::spawn(async move {
                run_one_queued_merge(state, task_id).await;
            });
        }
        return;
    };
    let repo_key = canonical_repo_lock_key(&repo_dir);
    if !state
        .orchestrator
        .try_claim_repo_merge_scheduler(&repo_key)
        .await
    {
        return;
    }

    tokio::spawn(async move {
        let mut trigger = Some(task_id);
        loop {
            let queued = queued_tasks_for_repo(&state, &repo_key, trigger.as_deref()).await;
            trigger = None;
            if queued.is_empty() {
                state
                    .orchestrator
                    .release_repo_merge_scheduler(&repo_key)
                    .await;
                if !queued_tasks_for_repo(&state, &repo_key, None).await.is_empty()
                    && state
                        .orchestrator
                        .try_claim_repo_merge_scheduler(&repo_key)
                        .await
                {
                    continue;
                }
                break;
            }
            if queued[0].merge_priority >= MERGE_PRIORITY_MAIN_FIX {
                let id = queued[0].id.clone();
                if state.orchestrator.try_claim_queued_merge_runner(&id).await {
                    run_one_queued_merge(state.clone(), id).await;
                }
                continue;
            }
            for task in queued {
                let id = task.id;
                if state.orchestrator.try_claim_queued_merge_runner(&id).await {
                    let st = state.clone();
                    tokio::spawn(async move {
                        run_one_queued_merge(st, id).await;
                    });
                }
            }
            state
                .orchestrator
                .release_repo_merge_scheduler(&repo_key)
                .await;
            if !queued_tasks_for_repo(&state, &repo_key, None).await.is_empty()
                && state
                    .orchestrator
                    .try_claim_repo_merge_scheduler(&repo_key)
                    .await
            {
                continue;
            }
            break;
        }
    });
}
