use super::types::{OrchTaskStep, StepState};
use crate::models::PlanEntry;
use std::collections::HashSet;

fn normalise(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn step_id(normalised: &str, occurrence: usize, taken: &HashSet<String>) -> String {
    (occurrence..)
        .map(|nth| {
            let seed = format!("{normalised}\u{0}{nth}");
            format!("s{:08x}", fnv1a(seed.as_bytes()) & 0xffff_ffff)
        })
        .find(|id| !taken.contains(id))
        .expect("an unbounded range always yields a free id")
}

pub fn merge_steps(
    prev: &[OrchTaskStep],
    entries: &[PlanEntry],
    now: &str,
    anchor_message_id: Option<&str>,
) -> Vec<OrchTaskStep> {
    let wanted: Vec<(String, &PlanEntry)> = entries
        .iter()
        .map(|entry| (normalise(&entry.content), entry))
        .filter(|(label, _)| !label.is_empty())
        .collect();
    let prev_labels: Vec<String> = prev.iter().map(|step| normalise(&step.label)).collect();
    let mut used = vec![false; prev.len()];
    let matches: Vec<Option<usize>> = wanted
        .iter()
        .map(|(label, _)| {
            let hit = (0..prev.len()).find(|&i| !used[i] && prev_labels[i] == *label);
            if let Some(i) = hit {
                used[i] = true;
            }
            hit
        })
        .collect();
    let mut taken: HashSet<String> = matches
        .iter()
        .flatten()
        .map(|&i| prev[i].id.clone())
        .collect();
    let mut seen: Vec<(&str, usize)> = Vec::new();

    wanted
        .iter()
        .zip(&matches)
        .map(|((label, entry), hit)| {
            let occurrence = match seen.iter_mut().find(|(l, _)| l == label) {
                Some((_, count)) => {
                    *count += 1;
                    *count
                }
                None => {
                    seen.push((label.as_str(), 0));
                    0
                }
            };
            let previous = hit.map(|i| &prev[i]);
            let id = match previous {
                Some(step) => step.id.clone(),
                None => {
                    let id = step_id(label, occurrence, &taken);
                    taken.insert(id.clone());
                    id
                }
            };
            let state = StepState::parse(&entry.status);
            let previous_start = previous.and_then(|step| step.started_at.clone());
            let began = previous_start.is_none() && state != StepState::Pending;
            let started_at = previous_start.or_else(|| began.then(|| now.to_string()));
            let anchor_message_id = previous
                .and_then(|step| step.anchor_message_id.clone())
                .or_else(|| {
                    began
                        .then(|| anchor_message_id.map(str::to_string))
                        .flatten()
                });
            let finished_at = state.is_terminal().then(|| {
                previous
                    .and_then(|step| step.finished_at.clone())
                    .unwrap_or_else(|| now.to_string())
            });
            OrchTaskStep {
                id,
                label: entry.content.trim().to_string(),
                state,
                started_at,
                finished_at,
                anchor_message_id,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(content: &str, status: &str) -> PlanEntry {
        PlanEntry {
            content: content.to_string(),
            status: status.to_string(),
            priority: None,
        }
    }

    #[test]
    fn keeps_ids_and_timestamps_across_updates() {
        let first = merge_steps(
            &[],
            &[entry("Write code", "in_progress"), entry("Run tests", "pending")],
            "t1",
            Some("m1"),
        );
        assert_eq!(first[0].state, StepState::InProgress);
        assert_eq!(first[0].started_at.as_deref(), Some("t1"));
        assert_eq!(first[0].anchor_message_id.as_deref(), Some("m1"));
        assert_eq!(first[1].started_at, None);

        let second = merge_steps(
            &first,
            &[entry("  write   CODE ", "completed"), entry("Run tests", "in_progress")],
            "t2",
            Some("m2"),
        );
        assert_eq!(second[0].id, first[0].id);
        assert_eq!(second[0].started_at.as_deref(), Some("t1"));
        assert_eq!(second[0].finished_at.as_deref(), Some("t2"));
        assert_eq!(second[0].anchor_message_id.as_deref(), Some("m1"));
        assert_eq!(second[1].id, first[1].id);
        assert_eq!(second[1].started_at.as_deref(), Some("t2"));
        assert_eq!(second[1].anchor_message_id.as_deref(), Some("m2"));
    }

    #[test]
    fn is_stable_when_nothing_changes() {
        let entries = [entry("A", "completed"), entry("B", "pending")];
        let first = merge_steps(&[], &entries, "t1", None);
        assert_eq!(merge_steps(&first, &entries, "t2", None), first);
    }

    #[test]
    fn duplicate_labels_get_distinct_ids() {
        let steps = merge_steps(&[], &[entry("Test", "pending"), entry("test", "pending")], "t", None);
        assert_ne!(steps[0].id, steps[1].id);
        let reordered = merge_steps(&steps, &[entry("test", "pending")], "t", None);
        let grown = merge_steps(&reordered, &[entry("Test", "pending"), entry("Test", "pending")], "t", None);
        assert_eq!(grown[0].id, reordered[0].id);
        assert_ne!(grown[0].id, grown[1].id);
    }

    #[test]
    fn terminal_without_start_and_reopening() {
        let done = merge_steps(&[], &[entry("A", "completed")], "t1", Some("m1"));
        assert_eq!(done[0].started_at.as_deref(), Some("t1"));
        assert_eq!(done[0].finished_at.as_deref(), Some("t1"));
        let reopened = merge_steps(&done, &[entry("A", "in_progress")], "t2", Some("m2"));
        assert_eq!(reopened[0].finished_at, None);
        assert_eq!(reopened[0].started_at.as_deref(), Some("t1"));
    }

    #[test]
    fn drops_missing_and_empty_steps() {
        let first = merge_steps(&[], &[entry("A", "pending"), entry("B", "pending")], "t", None);
        let next = merge_steps(&first, &[entry("  ", "pending"), entry("B", "failed")], "t2", None);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].id, first[1].id);
        assert_eq!(next[0].state, StepState::Failed);
    }
}
