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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::threads::time::{parse_ms, to_iso};

    fn failed_task(id: &str, updated_at: &str) -> OrchTask {
        OrchTask {
            id: id.to_string(),
            title: format!("Task {id}"),
            status: OrchTaskStatus::Failed,
            error: Some("build exited with 2".to_string()),
            updated_at: updated_at.to_string(),
            created_at: updated_at.to_string(),
            ..OrchTask::default()
        }
    }

    #[test]
    fn selects_unacknowledged_top_level_failed_tasks_newest_first() {
        let now = parse_ms("2026-12-27T01:00:00Z").unwrap();
        let parent = OrchTask {
            id: "parent".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..OrchTask::default()
        };
        let older = failed_task("f1", "2026-12-26T18:00:00Z");
        let newer = failed_task("f2", "2026-12-26T22:00:00Z");
        let mut sub = failed_task("f_sub", "2026-12-26T23:00:00Z");
        sub.parent_task_id = Some("parent".into());
        let mut acked = failed_task("f_ack", "2026-12-26T23:30:00Z");
        acked.acknowledged_at = Some("2026-12-26T23:40:00Z".into());

        let all = [&parent, &older, &newer, &sub, &acked];
        let known: HashSet<&str> = all.iter().map(|t| t.id.as_str()).collect();
        let got = failed_deck_candidates(
            all.iter().copied(),
            &known,
            &HashSet::new(),
            &BTreeMap::new(),
            now,
        );
        let ids: Vec<&str> = got.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["f2", "f1"]);
    }

    #[test]
    fn hides_dismissed_failures_until_they_fail_again() {
        let first_fail = parse_ms("2026-12-26T20:00:00Z").unwrap();
        let dismissed_at = first_fail + 60_000;
        let second_fail = dismissed_at + 60_000;
        let now = second_fail + 60_000;

        let mut task = failed_task("f1", &to_iso(first_fail));
        let mut dismissed = BTreeMap::new();
        dismissed.insert("f1".to_string(), dismissed_at);
        let known: HashSet<&str> = ["f1"].into_iter().collect();

        assert!(failed_deck_candidates(
            std::iter::once(&task),
            &known,
            &HashSet::new(),
            &dismissed,
            now
        )
        .is_empty());

        task.updated_at = to_iso(second_fail);
        let got = failed_deck_candidates(
            std::iter::once(&task),
            &known,
            &HashSet::new(),
            &dismissed,
            now,
        );
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "f1");
    }

    #[test]
    fn excludes_failures_older_than_window() {
        let now = parse_ms("2026-12-27T01:00:00Z").unwrap();
        let old = failed_task("f_old", "2026-12-10T00:00:00Z");
        let known: HashSet<&str> = ["f_old"].into_iter().collect();
        let got = failed_deck_candidates(
            std::iter::once(&old),
            &known,
            &HashSet::new(),
            &BTreeMap::new(),
            now,
        );
        assert!(got.is_empty());
    }
}
