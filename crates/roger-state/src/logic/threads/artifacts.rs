use super::text::collapse_whitespace;
use super::time::parse_ms;
use roger_protocol::OrchArtifact;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const ARTIFACT_PRIORITY: [&str; 11] = [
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

/// Longest pause between two artifacts of the same worker turn.
const BURST_GAP_MS: i64 = 2 * 60 * 1000;
const MAX_BURST_SPAN_MS: i64 = 5 * 60 * 1000;

/// Tabs shown on a Card before the rest move to All artifacts.
pub const DEFAULT_MAX_CARD_ARTIFACTS: usize = 4;

/// Newest first, with each id once.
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

/// The artifact behind an `artifact:` link: a full id, or the name an agent gave one.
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

/// Ids of the artifact on screen and its other versions, which need no link of their own.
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
    /// Identity shared by every revision.
    pub key: String,
    pub latest: &'a OrchArtifact,
    /// Oldest first, so index 0 is v1.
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

/// Revisions of the same artifact together, ordered by each group's newest revision.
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

/// One tab per version, oldest first, or none when there is only one version.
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

/// The latest version of each artifact, by kind and then oldest first.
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
    /// Artifacts attached to a decision request, if any.
    pub decision_artifacts: &'a [OrchArtifact],
    /// Set when curating for a Decision Card.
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
    /// Shown directly on the Card, newest first.
    pub visible: Vec<&'a OrchArtifact>,
    pub all: Vec<&'a OrchArtifact>,
    /// Revisions of one artifact count once.
    pub total_count: usize,
    pub hidden_count: usize,
    pub source: CurationSource,
}

/// Which artifacts appear on an Orchestrator Card. A Decision Card shows everything linked to it,
/// so options meant to be compared stay together. Otherwise the newest turn's artifacts are shown,
/// one per kind, so superseded drafts don't clutter the tabs.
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

/// The newest artifact of each kind from the turn that produced `newest`.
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

#[cfg(test)]
mod tests {
    use super::super::testing::merge;
    use super::*;

    fn artifact_with(id: &str, kind: &str, created_at: &str, patch: Value) -> OrchArtifact {
        let mut value = json!({
            "id": id,
            "task_id": "task_1",
            "kind": kind,
            "title": format!("{kind}-{id}"),
            "content": format!("content-{id}"),
            "created_at": format!("2026-12-19T{created_at}Z")
        });
        merge(&mut value, patch);
        serde_json::from_value(value).unwrap()
    }

    fn artifact(id: &str, kind: &str, created_at: &str) -> OrchArtifact {
        artifact_with(id, kind, created_at, json!({}))
    }

    fn titled(id: &str, kind: &str, created_at: &str, title: &str) -> OrchArtifact {
        artifact_with(id, kind, created_at, json!({ "title": title }))
    }

    fn linked(id: &str, kind: &str, created_at: &str, decision_id: &str) -> OrchArtifact {
        artifact_with(id, kind, created_at, json!({ "decision_id": decision_id }))
    }

    fn ids<'a>(artifacts: &[&'a OrchArtifact]) -> Vec<&'a str> {
        artifacts.iter().map(|a| a.id.as_str()).collect()
    }

    fn curate(task_artifacts: &[OrchArtifact]) -> CuratedCardArtifacts<'_> {
        curate_card_artifacts(&CurateOptions {
            task_artifacts,
            ..Default::default()
        })
    }

    #[test]
    fn sorts_newest_first_to_the_microsecond_and_drops_duplicates() {
        let artifacts = [
            artifact("a1", "spec", "10:00:00.000000"),
            artifact("a2", "mermaid", "10:05:00.100000"),
            artifact("a3", "mockup", "10:05:00.900000"),
            artifact("a5", "image", "10:06:00.000000"),
            artifact("a3", "mockup", "10:05:00.900000"),
            artifact("a4", "mockup", "10:05:00.900001"),
        ];
        let sorted = sort_artifacts_newest_first(&artifacts);
        assert_eq!(ids(&sorted), ["a5", "a4", "a3", "a2", "a1"]);
    }

    #[test]
    fn undated_artifacts_come_last_in_their_own_order() {
        let undated = |id| artifact_with(id, "doc", "", json!({ "created_at": "" }));
        let artifacts = [undated("x"), artifact("a", "doc", "10:00:00"), undated("y")];
        assert_eq!(
            ids(&sort_artifacts_newest_first(&artifacts)),
            ["a", "x", "y"]
        );
    }

    #[test]
    fn prefers_visual_artifacts_over_documents() {
        let [doc, spec, diagram, mockup, odd] = ["doc", "spec", "mermaid", "mockup", "odd"]
            .map(|kind| artifact(kind, kind, "10:00:00"));
        let pick = |artifacts: &[&OrchArtifact]| {
            pick_preferred_artifact(artifacts).map(|artifact| artifact.id.clone())
        };
        assert_eq!(pick(&[]), None);
        assert_eq!(pick(&[&doc, &spec]).unwrap(), "spec");
        assert_eq!(pick(&[&doc, &spec, &diagram]).unwrap(), "mermaid");
        assert_eq!(
            pick(&[&odd, &doc, &spec, &diagram, &mockup]).unwrap(),
            "mockup"
        );
        assert_eq!(pick(&[&odd]).unwrap(), "odd");
    }

    #[test]
    fn folds_revisions_into_one_group_with_the_oldest_first() {
        let artifacts = [
            titled("s2", "spec", "11:00:00", " slack  SETUP "),
            titled("m1", "spec", "10:00:01", "Manifest"),
            titled("s3", "spec", "12:00:00", "Slack setup — v3"),
            titled("s1", "spec", "10:00:00", "Slack setup"),
            titled("m2", "spec", "11:00:01", "Manifest (v2)"),
        ];
        let groups = group_artifact_versions(&artifacts);
        let latest: Vec<_> = groups
            .iter()
            .map(|group| group.latest.id.as_str())
            .collect();
        assert_eq!(latest, ["s3", "m2"]);
        assert_eq!(ids(&groups[0].versions), ["s1", "s2", "s3"]);
        assert_eq!(ids(&groups[1].versions), ["m1", "m2"]);
    }

    #[test]
    fn keeps_different_titles_kinds_and_threads_apart() {
        let artifacts = [
            titled("a", "spec", "10:00:00", "Plan"),
            titled("b", "doc", "10:00:00", "Plan"),
            artifact_with(
                "c",
                "spec",
                "10:00:00",
                json!({ "title": "Plan", "task_id": "task_2" }),
            ),
            titled("d", "spec", "10:00:00", "Plan appendix"),
            titled("e", "spec", "10:00:00", "IPv4"),
            titled("f", "spec", "10:00:00", "IPv6"),
        ];
        assert_eq!(group_artifact_versions(&artifacts).len(), 6);
    }

    #[test]
    fn only_a_revision_note_at_the_end_is_dropped() {
        for (title, base) in [
            ("plan v2", "plan"),
            ("plan: v10", "plan"),
            ("plan - v2", "plan"),
            ("plan (revised)", "plan"),
            ("plan(updated)", "plan"),
            ("plan (draft)", "plan (draft)"),
            ("plan (v)", "plan (v)"),
            ("ipv4", "ipv4"),
            ("v2", "v2"),
            ("v2 plan", "v2 plan"),
        ] {
            assert_eq!(strip_revision_suffix(title), base, "{title}");
        }
    }

    #[test]
    fn revisions_count_once_and_only_the_latest_linked_one_shows() {
        let plan = |id: &str, at: &str| {
            artifact_with(
                id,
                "spec",
                at,
                json!({ "title": "Plan", "decision_id": "d1" }),
            )
        };
        let artifacts = [
            plan("p1", "10:00:00"),
            plan("p2", "11:00:00"),
            artifact("o1", "doc", "09:00:00"),
        ];
        let result = curate_card_artifacts(&CurateOptions {
            task_artifacts: &artifacts,
            decision_id: Some("d1"),
            ..Default::default()
        });
        assert_eq!(ids(&result.visible), ["p2"]);
        assert_eq!((result.total_count, result.hidden_count), (2, 1));
    }

    #[test]
    fn a_thread_without_artifacts_is_empty() {
        assert_eq!(curate(&[]), CuratedCardArtifacts::default());
    }

    #[test]
    fn a_decision_shows_every_linked_option_of_one_kind() {
        let option = |id: &str, at: &str, title: &str| {
            artifact_with(
                id,
                "mockup",
                at,
                json!({ "decision_id": "dec_1", "title": title }),
            )
        };
        let artifacts = [
            artifact("spec_old", "spec", "10:00:00"),
            artifact("diag_old", "mermaid", "10:01:00"),
            option("opt_a", "10:05:00", "Option A: Compact"),
            option("opt_b", "10:05:02", "Option B: Expanded"),
        ];
        let result = curate_card_artifacts(&CurateOptions {
            task_artifacts: &artifacts,
            decision_id: Some("dec_1"),
            ..Default::default()
        });
        assert_eq!(result.source, CurationSource::Decision);
        assert_eq!(ids(&result.visible), ["opt_b", "opt_a"]);
        assert_eq!((result.total_count, result.hidden_count), (4, 2));
        assert_eq!(ids(&result.all), ["opt_b", "opt_a", "diag_old", "spec_old"]);
    }

    #[test]
    fn a_decisions_artifacts_count_before_the_thread_has_them() {
        let result = curate_card_artifacts(&CurateOptions {
            task_artifacts: &[artifact("doc_1", "doc", "10:00:00")],
            decision_artifacts: &[linked("img_dec", "image", "10:02:00", "dec_2")],
            decision_id: Some("dec_2"),
            ..Default::default()
        })
        .visible
        .iter()
        .map(|artifact| artifact.id.clone())
        .collect::<Vec<_>>();
        assert_eq!(result, ["img_dec"]);
    }

    #[test]
    fn hides_superseded_drafts_within_the_newest_turn() {
        let artifacts = [
            titled("diag_v1", "mermaid", "10:10:00", "Architecture v1"),
            titled("mock_v1", "mockup", "10:10:10", "Mockup v1"),
            titled("diag_v2", "mermaid", "10:10:40", "Architecture v2"),
            titled("mock_v2", "mockup", "10:10:50", "Mockup v2"),
            titled("spec_final", "spec", "10:10:55", "Final Spec"),
        ];
        let result = curate(&artifacts);
        assert_eq!(result.source, CurationSource::Curated);
        assert_eq!(ids(&result.visible), ["spec_final", "mock_v2", "diag_v2"]);
        assert_eq!((result.total_count, result.hidden_count), (3, 0));
    }

    #[test]
    fn drops_artifacts_of_an_older_turn() {
        let artifacts = [
            artifact("t1_spec", "spec", "10:00:00"),
            artifact("t1_diag", "mermaid", "10:00:20"),
            artifact("t2_mock", "mockup", "10:08:00"),
            artifact("t2_img", "image", "10:08:15"),
        ];
        let result = curate(&artifacts);
        assert_eq!(ids(&result.visible), ["t2_img", "t2_mock"]);
        assert_eq!((result.total_count, result.hidden_count), (4, 2));
    }

    #[test]
    fn a_long_turn_is_cut_at_five_minutes() {
        let artifacts = [
            artifact("a", "spec", "10:00:00"),
            artifact("b", "doc", "10:01:50"),
            artifact("c", "image", "10:03:40"),
            artifact("d", "mockup", "10:05:30"),
        ];
        assert_eq!(ids(&curate(&artifacts).visible), ["d", "c", "b"]);
    }

    #[test]
    fn a_later_artifact_replaces_those_of_an_answered_decision() {
        let artifacts = [
            linked("dec_spec", "spec", "10:05:00", "dec_old"),
            artifact("final_img", "image", "10:05:30"),
        ];
        let result = curate(&artifacts);
        assert_eq!(ids(&result.visible), ["final_img"]);
        assert_eq!((result.total_count, result.hidden_count), (2, 1));

        let result = curate(&artifacts[..1]);
        assert_eq!(ids(&result.visible), ["dec_spec"]);
        assert_eq!((result.total_count, result.hidden_count), (1, 0));
    }

    #[test]
    fn caps_the_tabs_but_keeps_the_preferred_artifact() {
        let artifacts = [
            artifact("mk", "mockup", "10:10:00"),
            artifact("u", "url", "10:10:05"),
            artifact("d", "doc", "10:10:10"),
            artifact("s", "spec", "10:10:15"),
            artifact("m", "mermaid", "10:10:20"),
        ];
        let result = curate_card_artifacts(&CurateOptions {
            task_artifacts: &artifacts,
            max_items: 3,
            ..Default::default()
        });
        assert_eq!(ids(&result.visible), ["m", "s", "mk"]);
        assert_eq!((result.total_count, result.hidden_count), (5, 2));
    }

    #[test]
    fn suppresses_the_current_artifact_and_its_other_versions() {
        let plan_1 = titled("oart_plan_1", "spec", "10:00:00", "Plan");
        let plan_2 = titled("oart_plan_2", "spec", "11:00:00", "Plan (v2)");
        let others = [
            plan_1,
            titled("oart_mock_1", "mockup", "10:30:00", "Plan"),
            titled("oart_other_1", "spec", "10:45:00", "Architecture notes"),
        ];
        let suppressed = collect_suppressed_artifact_ids(Some(&plan_2), &others);
        let expected = ["oart_plan_1", "oart_plan_2"].map(String::from);
        assert_eq!(suppressed, HashSet::from(expected));

        assert!(collect_suppressed_artifact_ids(None, &others).is_empty());
        let alone = collect_suppressed_artifact_ids(Some(&plan_2), &[]);
        assert_eq!(alone, HashSet::from(["oart_plan_2".to_owned()]));
    }

    #[test]
    fn a_link_opens_an_artifact_by_id_or_the_newest_with_its_name() {
        let named = |id: &str, at: &str| {
            artifact_with(id, "mockup", at, json!({ "metadata": { "ref": "orbit" } }))
        };
        let elsewhere = artifact("oart_9", "doc", "10:00:00");
        let by_id = HashMap::from([(elsewhere.id.clone(), elsewhere)]);
        let thread = [
            named("oart_1", "10:00:00"),
            named("oart_2", "11:00:00"),
            artifact("oart_3", "mockup", "12:00:00"),
        ];
        let resolve =
            |target| resolve_artifact_link(target, &by_id, &thread).map(|a| a.id.as_str());
        assert_eq!(resolve("oart_9"), Some("oart_9"));
        assert_eq!(resolve("oart_1"), None);
        assert_eq!(resolve("orbit"), Some("oart_2"));
        assert_eq!(resolve("missing"), None);
    }

    #[test]
    fn lists_the_latest_files_by_kind() {
        let artifacts = [
            artifact("u", "url", "09:00:00"),
            titled("s1", "spec", "10:00:00", "Plan"),
            titled("s2", "spec", "11:00:00", "Plan v2"),
            artifact("s0", "spec", "10:30:00"),
            artifact("m", "mockup", "12:00:00"),
        ];
        assert_eq!(ids(&list_thread_files(&artifacts)), ["m", "s0", "s2", "u"]);
    }

    #[test]
    fn version_tabs_mark_the_one_being_viewed() {
        let artifacts = ["a", "b", "c"].map(|id| artifact(id, "spec", "10:00:00"));
        let versions: Vec<_> = artifacts.iter().collect();
        let tabs = |count: usize, active: &str| -> Vec<String> {
            artifact_version_tabs(&versions[..count], active)
                .into_iter()
                .map(|tab| {
                    if tab.selected {
                        format!("[{}]", tab.label)
                    } else {
                        tab.label
                    }
                })
                .collect()
        };
        assert_eq!(tabs(3, "c"), ["v1", "v2", "[v3]"]);
        assert_eq!(tabs(3, "a"), ["[v1]", "v2", "v3"]);
        assert!(tabs(1, "a").is_empty());
    }
}
