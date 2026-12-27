use super::text::collapse_whitespace;
use super::time::parse_ms;
use roger_protocol::OrchArtifact;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const ARTIFACT_PRIORITY: [&str; 12] = [
    "design",
    "mockup",
    "image",
    "video",
    "mermaid",
    "test_results",
    "spec",
    "doc",
    "script",
    "diff",
    "review_guide",
    "url",
];

const BURST_GAP_MS: i64 = 2 * 60 * 1000;
const MAX_BURST_SPAN_MS: i64 = 5 * 60 * 1000;

pub const DEFAULT_MAX_CARD_ARTIFACTS: usize = 4;

pub fn sort_artifacts_newest_first<'a>(
    artifacts: impl IntoIterator<Item = &'a OrchArtifact>,
) -> Vec<&'a OrchArtifact> {
    let mut dated: Vec<_> = artifacts
        .into_iter()
        .map(|artifact| (parse_ms(&artifact.created_at), artifact))
        .collect();
    // why: comparing the text orders times that differ by less than a millisecond.
    dated.sort_by(|(a_ms, a), (b_ms, b)| {
        b_ms.cmp(a_ms).then_with(|| b.created_at.cmp(&a.created_at))
    });
    let mut seen = HashSet::new();
    dated
        .into_iter()
        .map(|(_, artifact)| artifact)
        .filter(|artifact| seen.insert(artifact.id.as_str()))
        .collect()
}

pub fn resolve_artifact_link<'a>(
    target: &str,
    artifact_by_id: &'a HashMap<String, OrchArtifact>,
    thread_artifacts: &'a [OrchArtifact],
) -> Option<&'a OrchArtifact> {
    if target.starts_with("oart_") {
        return artifact_by_id.get(target);
    }
    let named = thread_artifacts
        .iter()
        .filter(|artifact| artifact.metadata.get("ref").and_then(Value::as_str) == Some(target));
    sort_artifacts_newest_first(named).first().copied()
}

/// why: the other versions of the artifact on screen need no link of their own.
pub fn collect_suppressed_artifact_ids(
    current: Option<&OrchArtifact>,
    thread_artifacts: &[OrchArtifact],
) -> HashSet<String> {
    let Some(current) = current else {
        return HashSet::new();
    };
    group_artifact_versions(std::iter::once(current).chain(thread_artifacts))
        .into_iter()
        .find(|group| {
            group
                .versions
                .iter()
                .any(|version| version.id == current.id)
        })
        .into_iter()
        .flat_map(|group| group.versions)
        .map(|version| version.id.clone())
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ArtifactVersionGroup<'a> {
    pub key: String,
    pub latest: &'a OrchArtifact,
    pub versions: Vec<&'a OrchArtifact>,
}

fn strip_version_number(text: &str) -> Option<&str> {
    let head = text.trim_end_matches(|c: char| c.is_ascii_digit());
    (head.len() < text.len())
        .then(|| head.strip_suffix('v'))
        .flatten()
}

/// why: agents often retitle a revision "Plan v2" or "Plan (revised)"; it is still the same
/// artifact.
fn strip_revision_suffix(title: &str) -> &str {
    let bracketed = title
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once('('))
        .filter(|(_, note)| {
            matches!(*note, "revised" | "updated") || strip_version_number(note) == Some("")
        });
    if let Some((base, _)) = bracketed {
        return base.trim_end();
    }
    let is_separator = |c: char| c.is_whitespace() || "-–—:·".contains(c);
    strip_version_number(title)
        .filter(|base| base.ends_with(is_separator))
        .map_or(title, |base| base.trim_end_matches(is_separator))
}

fn artifact_version_key(artifact: &OrchArtifact) -> String {
    let title = collapse_whitespace(&artifact.title.to_lowercase());
    json!([
        artifact.task_id,
        artifact.kind,
        strip_revision_suffix(&title)
    ])
    .to_string()
}

pub fn group_artifact_versions<'a>(
    artifacts: impl IntoIterator<Item = &'a OrchArtifact>,
) -> Vec<ArtifactVersionGroup<'a>> {
    let mut groups: Vec<ArtifactVersionGroup> = Vec::new();
    let mut index_by_key = HashMap::new();
    for artifact in sort_artifacts_newest_first(artifacts) {
        let key = artifact_version_key(artifact);
        let index = *index_by_key.entry(key.clone()).or_insert(groups.len());
        match groups.get_mut(index) {
            Some(group) => group.versions.push(artifact),
            None => groups.push(ArtifactVersionGroup {
                key,
                latest: artifact,
                versions: vec![artifact],
            }),
        }
    }
    for group in &mut groups {
        group.versions.reverse();
    }
    groups
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactVersionTab<'a> {
    pub artifact_id: &'a str,
    pub label: String,
    pub selected: bool,
}

pub fn artifact_version_tabs<'a>(
    versions: &[&'a OrchArtifact],
    active_id: &str,
) -> Vec<ArtifactVersionTab<'a>> {
    if versions.len() < 2 {
        return Vec::new();
    }
    versions
        .iter()
        .enumerate()
        .map(|(index, version)| ArtifactVersionTab {
            artifact_id: &version.id,
            label: format!("v{}", index + 1),
            selected: version.id == active_id,
        })
        .collect()
}

fn kind_rank(artifact: &OrchArtifact) -> Option<usize> {
    ARTIFACT_PRIORITY
        .iter()
        .position(|kind| *kind == artifact.kind)
}

pub fn list_thread_files(artifacts: &[OrchArtifact]) -> Vec<&OrchArtifact> {
    let mut files: Vec<_> = group_artifact_versions(artifacts)
        .into_iter()
        .map(|group| group.latest)
        .collect();
    files.sort_by(|a, b| {
        kind_rank(a)
            .cmp(&kind_rank(b))
            .then_with(|| a.created_at.cmp(&b.created_at))
    });
    files
}

pub fn pick_preferred_artifact<'a>(artifacts: &[&'a OrchArtifact]) -> Option<&'a OrchArtifact> {
    artifacts
        .iter()
        .copied()
        .min_by_key(|artifact| kind_rank(artifact).unwrap_or(usize::MAX))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurateOptions<'a> {
    pub task_artifacts: &'a [OrchArtifact],
    pub task_id: Option<&'a str>,
    pub decision_artifacts: &'a [OrchArtifact],
    pub decision_id: Option<&'a str>,
    pub max_items: usize,
}

impl Default for CurateOptions<'_> {
    fn default() -> Self {
        Self {
            task_artifacts: &[],
            task_id: None,
            decision_artifacts: &[],
            decision_id: None,
            max_items: DEFAULT_MAX_CARD_ARTIFACTS,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CurationSource {
    Decision,
    Curated,
    #[default]
    Empty,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CuratedCardArtifacts<'a> {
    pub visible: Vec<&'a OrchArtifact>,
    pub all: Vec<&'a OrchArtifact>,
    pub total_count: usize,
    pub hidden_count: usize,
    pub source: CurationSource,
}

/// why: a Decision Card keeps linked options to compare; others show the newest per kind.
pub fn curate_card_artifacts<'a>(options: &CurateOptions<'a>) -> CuratedCardArtifacts<'a> {
    let owned = options.task_artifacts.iter().filter(|artifact| {
        options
            .task_id
            .is_none_or(|task_id| artifact.task_id == task_id)
    });
    let all = sort_artifacts_newest_first(options.decision_artifacts.iter().chain(owned));
    let Some(newest) = all.first() else {
        return CuratedCardArtifacts::default();
    };
    let total_count = group_artifact_versions(all.iter().copied()).len();

    let linked_to_decision = all.iter().copied().filter(|artifact| {
        options.decision_id.is_some() && artifact.decision_id.as_deref() == options.decision_id
    });
    let linked: Vec<_> =
        group_artifact_versions(options.decision_artifacts.iter().chain(linked_to_decision))
            .into_iter()
            .map(|group| group.latest)
            .collect();
    let (visible, source) = if linked.is_empty() {
        let turn = latest_per_kind(newest, &all[1..]);
        (cap_tabs(turn, options.max_items), CurationSource::Curated)
    } else {
        (linked, CurationSource::Decision)
    };
    CuratedCardArtifacts {
        hidden_count: total_count.saturating_sub(visible.len()),
        visible,
        all,
        total_count,
        source,
    }
}

fn latest_per_kind<'a>(
    newest: &'a OrchArtifact,
    older: &[&'a OrchArtifact],
) -> Vec<&'a OrchArtifact> {
    let newest_ms = parse_ms(&newest.created_at);
    let mut previous_ms = newest_ms;
    let mut kinds = HashSet::from([newest.kind.as_str()]);
    let mut kept = vec![newest];
    for artifact in older {
        // why: an artifact attached to another decision belongs to an earlier turn.
        if artifact.decision_id.is_some() && artifact.decision_id != newest.decision_id {
            continue;
        }
        let ms = parse_ms(&artifact.created_at);
        if let (Some(newest_ms), Some(previous), Some(ms)) = (newest_ms, previous_ms, ms) {
            if previous - ms > BURST_GAP_MS || newest_ms - ms > MAX_BURST_SPAN_MS {
                break;
            }
            previous_ms = Some(ms);
        }
        if kinds.insert(&artifact.kind) {
            kept.push(artifact);
        }
    }
    kept
}

fn cap_tabs(mut artifacts: Vec<&OrchArtifact>, max_items: usize) -> Vec<&OrchArtifact> {
    let cap = max_items.max(1);
    let preferred = pick_preferred_artifact(&artifacts);
    artifacts.truncate(cap);
    if let Some(preferred) = preferred {
        if artifacts.iter().all(|artifact| artifact.id != preferred.id) {
            artifacts[cap - 1] = preferred;
        }
    }
    artifacts
}
