use super::threads_hud::thread_timestamp_ms;
use roger_protocol::{OrchTask, OrchTaskStatus};
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};

const FAILED_CARD_WINDOW_MS: i64 = 24 * 60 * 60 * 1000;

pub fn dismiss_timestamp(now_ms: i64, task: Option<&OrchTask>) -> i64 {
    now_ms.max(task.and_then(thread_timestamp_ms).unwrap_or(0))
}

pub fn failed_deck_candidates<'a>(
    tasks: impl IntoIterator<Item = &'a OrchTask>,
    known_task_ids: &HashSet<&str>,
    acknowledged_ids: &HashSet<&str>,
    dismissed_ended: &BTreeMap<String, i64>,
    now_ms: i64,
) -> Vec<&'a OrchTask> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut candidates: Vec<&'a OrchTask> = Vec::new();
    for task in tasks {
        if task.status != OrchTaskStatus::Failed {
            continue;
        }
        if !seen.insert(task.id.as_str()) {
            continue;
        }
        if task.acknowledged_at.is_some() || acknowledged_ids.contains(task.id.as_str()) {
            continue;
        }
        let is_subthread = task
            .parent_task_id
            .as_deref()
            .is_some_and(|parent| known_task_ids.contains(parent));
        if is_subthread {
            continue;
        }
        let updated = thread_timestamp_ms(task);
        if let Some(&dismissed_at) = dismissed_ended.get(&task.id) {
            if !updated.is_some_and(|ts| ts > dismissed_at) {
                continue;
            }
        }
        if now_ms > 0 {
            if let Some(ts) = updated {
                if now_ms - ts > FAILED_CARD_WINDOW_MS {
                    continue;
                }
            }
        }
        candidates.push(task);
    }
    candidates.sort_by_cached_key(|task| (Reverse(thread_timestamp_ms(task)), task.id.as_str()));
    candidates
}
