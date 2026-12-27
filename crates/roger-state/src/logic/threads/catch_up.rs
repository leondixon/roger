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
