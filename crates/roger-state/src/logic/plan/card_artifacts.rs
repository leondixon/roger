use super::text::{collapse_and_trim, is_space, parse_timestamp_ms, trim_end};
use roger_protocol::OrchArtifact;
use std::cmp::Reverse;
use std::collections::HashSet;

const PRIORITY: [&str; 11] = [
    "design",
    "mockup",
    "image",
    "video",
    "mermaid",
    "spec",
    "doc",
    "script",
    "diff",
    "review_guide",
    "url",
];
const BURST_GAP_MS: i64 = 2 * 60 * 1000;
const MAX_BURST_SPAN_MS: i64 = 5 * 60 * 1000;
const MAX_CARD_ARTIFACTS: usize = 4;

fn newest_first<'a>(artifacts: impl Iterator<Item = &'a OrchArtifact>) -> Vec<&'a OrchArtifact> {
    let mut sorted: Vec<_> = artifacts.collect();
    sorted.sort_by_cached_key(|a| {
        Reverse((parse_timestamp_ms(&a.created_at), a.created_at.as_str()))
    });
    let mut seen = HashSet::new();
    sorted.retain(|a| seen.insert(a.id.as_str()));
    sorted
}

fn latest_versions<'a>(artifacts: impl Iterator<Item = &'a OrchArtifact>) -> Vec<&'a OrchArtifact> {
    let mut latest = newest_first(artifacts);
    let mut seen = HashSet::new();
    latest.retain(|a| seen.insert((a.task_id.as_str(), a.kind.as_str(), version_title(&a.title))));
    latest
}

// why: agents often retitle a revision "Plan v2" or "Plan (revised)"; it is the same artifact.
fn version_title(title: &str) -> String {
    let title = collapse_and_trim(&title.to_lowercase());
    let is_version = |text: &str| {
        text.strip_prefix('v')
            .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
    };
    if let Some((head, tag)) = title.strip_suffix(')').and_then(|t| t.rsplit_once('(')) {
        if matches!(tag, "revised" | "updated") || is_version(tag) {
            return trim_end(head).to_string();
        }
    }
    let before_digits = title.trim_end_matches(|c: char| c.is_ascii_digit());
    if before_digits.len() < title.len() {
        if let Some(head) = before_digits.strip_suffix('v') {
            let separator = |c: char| is_space(c) || matches!(c, '-' | '–' | '—' | ':' | '·');
            let stem = head.trim_end_matches(separator);
            if stem.len() < head.len() {
                return stem.to_string();
            }
        }
    }
    title
}

fn preferred<'a>(artifacts: &[&'a OrchArtifact]) -> Option<&'a OrchArtifact> {
    PRIORITY
        .iter()
        .find_map(|kind| artifacts.iter().find(|a| a.kind == *kind))
        .or(artifacts.first())
        .copied()
}

/// Artifacts a decision card shows: the ones linked to it, else the newest turn's latest per kind.
pub(super) fn visible_card_artifacts<'a>(
    task_artifacts: &'a [OrchArtifact],
    decision_artifacts: &'a [OrchArtifact],
    decision_id: &str,
) -> Vec<&'a OrchArtifact> {
    let all = newest_first(decision_artifacts.iter().chain(task_artifacts));
    let linked = latest_versions(
        decision_artifacts.iter().chain(
            all.iter()
                .copied()
                .filter(|a| a.decision_id.as_deref() == Some(decision_id)),
        ),
    );
    if !linked.is_empty() {
        return linked;
    }
    let Some(&newest) = all.first() else {
        return Vec::new();
    };

    let newest_ms = parse_timestamp_ms(&newest.created_at);
    let mut prev_ms = newest_ms;
    let mut kinds = HashSet::from([newest.kind.as_str()]);
    let mut latest_per_kind = vec![newest];
    for &artifact in &all[1..] {
        if artifact.decision_id.is_some() && artifact.decision_id != newest.decision_id {
            continue;
        }
        let ms = parse_timestamp_ms(&artifact.created_at);
        if let (Some(newest_ms), Some(prev), Some(ms)) = (newest_ms, prev_ms, ms) {
            if prev - ms > BURST_GAP_MS || newest_ms - ms > MAX_BURST_SPAN_MS {
                break;
            }
            prev_ms = Some(ms);
        }
        if kinds.insert(artifact.kind.as_str()) {
            latest_per_kind.push(artifact);
        }
    }

    let best = preferred(&latest_per_kind);
    latest_per_kind.truncate(MAX_CARD_ARTIFACTS);
    if let Some(best) = best {
        if !latest_per_kind.iter().any(|a| a.id == best.id) {
            latest_per_kind[MAX_CARD_ARTIFACTS - 1] = best;
        }
    }
    latest_per_kind
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(id: &str, kind: &str, minute: u32) -> OrchArtifact {
        OrchArtifact {
            id: id.to_string(),
            kind: kind.to_string(),
            title: id.to_string(),
            created_at: format!("2026-12-20T10:{minute:02}:00Z"),
            ..OrchArtifact::default()
        }
    }

    fn ids(artifacts: &[&OrchArtifact]) -> Vec<String> {
        artifacts.iter().map(|a| a.id.clone()).collect()
    }

    #[test]
    fn prefers_linked_artifacts_and_keeps_their_latest_version() {
        let linked = |id: &str, title: &str, minute| OrchArtifact {
            title: title.to_string(),
            decision_id: Some("dec".to_string()),
            ..artifact(id, "spec", minute)
        };
        let task = [
            linked("v1", "Plan", 0),
            linked("v2", "Plan v2", 1),
            linked("v3", "Plan (revised)", 2),
            artifact("later", "doc", 9),
        ];
        assert_eq!(ids(&visible_card_artifacts(&task, &[], "dec")), ["v3"]);
    }

    #[test]
    fn falls_back_to_the_newest_burst_and_keeps_the_preferred_kind() {
        let task = [
            artifact("old", "design", 0),
            artifact("mockup", "mockup", 10),
            artifact("spec", "spec", 11),
            artifact("doc", "doc", 11),
            artifact("diff", "diff", 12),
            artifact("url", "url", 12),
        ];
        assert_eq!(
            ids(&visible_card_artifacts(&task, &[], "dec")),
            ["diff", "url", "spec", "mockup"]
        );
    }
}
