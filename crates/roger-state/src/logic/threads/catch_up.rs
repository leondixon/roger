use super::threads_hud::thread_timestamp_ms;
use super::time::parse_ms;
use crate::{DeckCard, DeckCardKind};
use roger_protocol::{OrchEventRecord, OrchTask, OrchTaskStatus};
use std::collections::{HashMap, HashSet};

pub const AWAY_THRESHOLD_MS: i64 = 15 * 60 * 1000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CatchUpSummary {
    pub finished: usize,
    pub failed: usize,
    pub waiting: usize,
}

impl CatchUpSummary {
    pub fn is_empty(self) -> bool {
        self.finished == 0 && self.failed == 0 && self.waiting == 0
    }
}

pub fn summarize_catch_up(
    events: &[OrchEventRecord],
    tasks: &[&OrchTask],
    deck_cards: &[DeckCard],
    since_ms: i64,
    now_ms: i64,
) -> Option<CatchUpSummary> {
    if since_ms <= 0 || now_ms <= since_ms || now_ms - since_ms < AWAY_THRESHOLD_MS {
        return None;
    }

    let task_map: HashMap<&str, &OrchTask> = tasks.iter().map(|t| (t.id.as_str(), *t)).collect();
    let is_subthread = |task_id: &str| {
        task_map.get(task_id).is_some_and(|task| {
            task.parent_task_id
                .as_deref()
                .is_some_and(|parent| task_map.contains_key(parent))
        })
    };

    let waiting_cards: HashSet<&str> = deck_cards
        .iter()
        .filter(|card| {
            matches!(
                card.kind,
                DeckCardKind::Plan
                    | DeckCardKind::Decision
                    | DeckCardKind::Permission
                    | DeckCardKind::Approval
                    | DeckCardKind::Review
                    | DeckCardKind::Audit
                    | DeckCardKind::Results
            )
        })
        .flat_map(|card| card.task_ids())
        .collect();

    let mut finished_ids: HashSet<&str> = HashSet::new();
    let mut failed_ids: HashSet<&str> = HashSet::new();
    let mut waiting_ids: HashSet<&str> = HashSet::new();

    for event in events {
        let Some(ts) = parse_ms(&event.created_at) else {
            continue;
        };
        if ts <= since_ms {
            continue;
        }
        let Some(task_id) = event.task_id.as_deref().filter(|id| !id.is_empty()) else {
            continue;
        };
        if is_subthread(task_id) {
            continue;
        }
        match event.event_type.as_str() {
            "task_completed" | "task_merge_completed" => {
                finished_ids.insert(task_id);
            }
            "task_failed" => {
                failed_ids.insert(task_id);
            }
            "decision_requested" | "approval_requested" | "permission_requested" => {
                waiting_ids.insert(task_id);
            }
            _ => {}
        }
    }

    for &task in tasks {
        if is_subthread(&task.id) {
            continue;
        }
        let Some(ts) = thread_timestamp_ms(task) else {
            continue;
        };
        if ts <= since_ms {
            continue;
        }
        match task.status {
            OrchTaskStatus::Failed => {
                failed_ids.insert(&task.id);
            }
            OrchTaskStatus::Completed => {
                if task.merged_at.is_some() || task.acknowledged_at.is_some() {
                    finished_ids.insert(&task.id);
                } else {
                    waiting_ids.insert(&task.id);
                }
            }
            OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::NeedsDecision
            | OrchTaskStatus::NeedsApproval => {
                waiting_ids.insert(&task.id);
            }
            _ => {}
        }
    }

    let mut final_finished = HashSet::new();
    let mut final_failed = HashSet::new();
    let mut final_waiting = HashSet::new();

    let touched: HashSet<&str> = finished_ids
        .iter()
        .chain(&failed_ids)
        .chain(&waiting_ids)
        .copied()
        .collect();

    for id in touched {
        let task = task_map.get(id).copied();
        let is_failed = task.is_some_and(|t| t.status == OrchTaskStatus::Failed);
        let is_settled = task.is_some_and(|t| {
            t.status == OrchTaskStatus::Completed
                && (t.merged_at.is_some() || t.acknowledged_at.is_some())
        });
        let is_cancelled = task.is_some_and(|t| t.status == OrchTaskStatus::Cancelled);
        let is_waiting = waiting_cards.contains(id)
            || task.is_some_and(|t| {
                matches!(
                    t.status,
                    OrchTaskStatus::ReadyToShip
                        | OrchTaskStatus::NeedsDecision
                        | OrchTaskStatus::NeedsApproval
                ) || (t.status == OrchTaskStatus::Completed
                    && t.merged_at.is_none()
                    && t.acknowledged_at.is_none())
            });

        if is_cancelled {
            continue;
        }
        if is_failed {
            final_failed.insert(id);
        } else if is_waiting {
            final_waiting.insert(id);
        } else if is_settled || (task.is_none() && finished_ids.contains(id)) {
            final_finished.insert(id);
        }
    }

    let summary = CatchUpSummary {
        finished: final_finished.len(),
        failed: final_failed.len(),
        waiting: final_waiting.len(),
    };
    (!summary.is_empty()).then_some(summary)
}

pub fn format_catch_up_line(summary: CatchUpSummary) -> String {
    let mut parts = Vec::with_capacity(3);
    if summary.finished > 0 {
        parts.push(format!("{} finished", summary.finished));
    }
    if summary.failed > 0 {
        parts.push(format!("{} failed", summary.failed));
    }
    if summary.waiting > 0 {
        parts.push(format!("{} waiting", summary.waiting));
    }
    format!("While you were away: {}", parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::threads::time::to_iso;

    fn task(id: &str, status: OrchTaskStatus, updated_ms: i64) -> OrchTask {
        OrchTask {
            id: id.into(),
            title: id.into(),
            status,
            updated_at: to_iso(updated_ms),
            created_at: to_iso(updated_ms - 60_000),
            ..OrchTask::default()
        }
    }

    #[test]
    fn suppresses_when_away_less_than_threshold_or_nothing_changed() {
        let now = 1_798_320_000_000;
        let recent = now - 5 * 60 * 1000;
        let t = task("t1", OrchTaskStatus::Failed, now - 1000);
        assert_eq!(summarize_catch_up(&[], &[&t], &[], recent, now), None);

        let away = now - 30 * 60 * 1000;
        let old = task("t2", OrchTaskStatus::Failed, away - 5000);
        assert_eq!(summarize_catch_up(&[], &[&old], &[], away, now), None);
    }

    #[test]
    fn counts_finished_failed_and_waiting_without_double_counting_or_subthreads() {
        let now = 1_798_320_000_000;
        let away = now - 60 * 60 * 1000;
        let after = away + 10 * 60 * 1000;

        let mut merged = task("t_merged", OrchTaskStatus::Completed, after);
        merged.merged_at = Some(to_iso(after));
        let failed = task("t_failed", OrchTaskStatus::Failed, after);
        let waiting = task("t_wait", OrchTaskStatus::ReadyToShip, after);
        let mut sub_failed = task("t_sub", OrchTaskStatus::Failed, after);
        sub_failed.parent_task_id = Some("t_wait".into());
        let resolved = task("t_running", OrchTaskStatus::Running, after);

        let events = vec![
            OrchEventRecord {
                id: "e1".into(),
                event_type: "task_completed".into(),
                task_id: Some("t_wait".into()),
                created_at: to_iso(after),
                ..Default::default()
            },
            OrchEventRecord {
                id: "e2".into(),
                event_type: "task_merge_completed".into(),
                task_id: Some("t_merged".into()),
                created_at: to_iso(after),
                ..Default::default()
            },
            OrchEventRecord {
                id: "e3".into(),
                event_type: "task_failed".into(),
                task_id: Some("t_failed".into()),
                created_at: to_iso(after),
                ..Default::default()
            },
            OrchEventRecord {
                id: "e4".into(),
                event_type: "decision_requested".into(),
                task_id: Some("t_running".into()),
                created_at: to_iso(after),
                ..Default::default()
            },
        ];

        let tasks = [&merged, &failed, &waiting, &sub_failed, &resolved];
        let summary = summarize_catch_up(&events, &tasks, &[], away, now).unwrap();
        assert_eq!(
            summary,
            CatchUpSummary {
                finished: 1,
                failed: 1,
                waiting: 1
            }
        );
        assert_eq!(
            format_catch_up_line(summary),
            "While you were away: 1 finished, 1 failed, 1 waiting"
        );
    }

    #[test]
    fn omits_zero_buckets_in_catch_up_line() {
        assert_eq!(
            format_catch_up_line(CatchUpSummary {
                finished: 2,
                failed: 0,
                waiting: 1,
            }),
            "While you were away: 2 finished, 1 waiting"
        );
        assert_eq!(
            format_catch_up_line(CatchUpSummary {
                finished: 0,
                failed: 1,
                waiting: 0,
            }),
            "While you were away: 1 failed"
        );
    }
}
