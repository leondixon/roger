use super::diff::{parse_unified_diff, ParsedDiffFile};
use roger_protocol::{
    ChangeGuideFile, HunkReview, HunkVerdict, ReviewHunk, ReviewLevel, ReviewTier,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffTierFilter {
    #[default]
    All,
    WorthReview,
    HideLowPriority,
}

impl DiffTierFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::WorthReview, Self::HideLowPriority];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::WorthReview => "Worth Review",
            Self::HideLowPriority => "Hide Low Priority",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::All => "Every changed file",
            Self::WorthReview => "Unreviewed Must Review and Skim files",
            Self::HideLowPriority => "Hide lockfiles, generated files, docs and formatting",
        }
    }
}

pub fn review_level_label(level: ReviewLevel) -> &'static str {
    match level {
        ReviewLevel::Critical => "Critical",
        ReviewLevel::High => "High",
        ReviewLevel::Medium => "Medium",
        ReviewLevel::Low => "Low",
        ReviewLevel::Unknown => "Unknown",
    }
}

pub fn tier_label(tier: ReviewTier) -> &'static str {
    match tier {
        ReviewTier::MustReview => "Must Review",
        ReviewTier::Skim => "Skim",
        ReviewTier::LowPriority => "Low Priority",
        ReviewTier::Unknown => "Unknown",
    }
}

pub fn format_count(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Splits a path into its directory, with the trailing slash, and file name.
pub fn split_path(path: &str) -> (&str, &str) {
    path.split_at(path.rfind('/').map_or(0, |at| at + 1))
}

/// Path that keys a parsed file against guide metadata and reviewed state.
pub fn parsed_file_key(file: &ParsedDiffFile) -> &str {
    match file.new_path.as_str() {
        "" => &file.display_path,
        path => path,
    }
}

pub fn toggle_reviewed_path(reviewed: &[String], path: &str) -> Vec<String> {
    let mut next: Vec<String> = reviewed.iter().filter(|p| *p != path).cloned().collect();
    if next.len() == reviewed.len() {
        next.push(path.to_string());
    }
    next
}

pub fn filter_files_by_tier<'a>(
    files: &'a [ParsedDiffFile],
    guide: &HashMap<String, ChangeGuideFile>,
    filter: DiffTierFilter,
    reviewed: &HashSet<String>,
) -> Vec<&'a ParsedDiffFile> {
    files
        .iter()
        .filter(|file| {
            let key = parsed_file_key(file);
            let known = guide.get(key).or_else(|| guide.get(&file.old_path));
            // why: hiding a file the guide never classified would hide a real change.
            match known.map(|known| known.tier) {
                None => true,
                _ if filter == DiffTierFilter::All => true,
                Some(ReviewTier::LowPriority) => false,
                Some(_) => filter != DiffTierFilter::WorthReview || !reviewed.contains(key),
            }
        })
        .collect()
}

/// Hunks are indices into `HunkReview::hunks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFileGroup {
    pub path: String,
    pub hunks: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewStoryLayout {
    /// Only the hunks to review, riskiest file first.
    pub files: Vec<ReviewFileGroup>,
    /// Related hunks that stay collapsed with the story.
    pub rest: Vec<usize>,
    pub review_count: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewLayout {
    /// One entry per `HunkReview::stories`, in the same order.
    pub stories: Vec<ReviewStoryLayout>,
    pub unranked: Vec<usize>,
    pub more: Vec<usize>,
    /// Every hunk to review, in the order shown.
    pub to_review: Vec<usize>,
    pub total: usize,
}

pub fn build_review_layout(review: &HunkReview) -> ReviewLayout {
    let by_key: HashMap<&str, usize> = review
        .hunks
        .iter()
        .enumerate()
        .map(|(index, hunk)| (hunk.key.as_str(), index))
        .collect();
    let mut placed = HashSet::new();
    let mut layout = ReviewLayout {
        total: review.hunks.len(),
        ..ReviewLayout::default()
    };
    for story in &review.stories {
        let mut view = ReviewStoryLayout::default();
        for index in story
            .hunk_keys
            .iter()
            .filter_map(|k| by_key.get(k.as_str()))
        {
            let hunk = &review.hunks[*index];
            placed.insert(hunk.key.as_str());
            view.total += 1;
            if hunk.verdict != HunkVerdict::Review {
                view.rest.push(*index);
                continue;
            }
            view.review_count += 1;
            layout.to_review.push(*index);
            match view.files.last_mut() {
                Some(last) if last.path == hunk.path => last.hunks.push(*index),
                _ => view.files.push(ReviewFileGroup {
                    path: hunk.path.clone(),
                    hunks: vec![*index],
                }),
            }
        }
        layout.stories.push(view);
    }
    for (index, hunk) in review.hunks.iter().enumerate() {
        if placed.contains(hunk.key.as_str()) {
            continue;
        }
        match hunk.verdict {
            HunkVerdict::Unranked => layout.unranked.push(index),
            _ => layout.more.push(index),
        }
    }
    layout
}

pub fn review_hunk_count(review: &HunkReview) -> usize {
    review
        .hunks
        .iter()
        .filter(|hunk| hunk.verdict == HunkVerdict::Review)
        .count()
}

/// Ticking a whole file in the Diff tab counts for each of its hunks.
pub fn is_hunk_reviewed(reviewed: &HashSet<String>, hunk: &ReviewHunk) -> bool {
    reviewed.contains(&hunk.key) || reviewed.contains(&hunk.path)
}

/// Unticking a hunk of a file ticked as a whole keeps the file's other hunks reviewed.
pub fn toggle_reviewed_hunk(
    reviewed: &[String],
    hunk: &ReviewHunk,
    hunks: &[ReviewHunk],
) -> Vec<String> {
    if !reviewed.contains(&hunk.path) {
        return toggle_reviewed_path(reviewed, &hunk.key);
    }
    let kept = reviewed
        .iter()
        .filter(|entry| **entry != hunk.path && **entry != hunk.key);
    let siblings = hunks
        .iter()
        .filter(|other| other.path == hunk.path && other.key != hunk.key)
        .map(|other| &other.key);
    let mut seen = HashSet::new();
    kept.chain(siblings)
        .filter(|entry| seen.insert(*entry))
        .cloned()
        .collect()
}

pub fn parse_hunk_patch(path: &str, patch: &str) -> Option<ParsedDiffFile> {
    if patch.is_empty() {
        return None;
    }
    let diff = format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{patch}");
    parse_unified_diff(&diff, &[], false).into_iter().next()
}

/// Keyboard step through a list: enters at the near edge when nothing is focused, then clamps.
pub fn step_index(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match current {
        Some(current) => current.saturating_add_signed(delta).min(last),
        None if delta >= 0 => 0,
        None => last,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::ReviewStory;

    const RAW_DIFF: &str = "diff --git a/src/a.ts b/src/a.ts\n--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1,1 +1,2 @@\n const a = 1;\n+const b = 2;\ndiff --git a/old/name.ts b/new/name.ts\nsimilarity index 90%\nrename from old/name.ts\nrename to new/name.ts\n--- a/old/name.ts\n+++ b/new/name.ts\n@@ -1,1 +1,1 @@\n-x\n+y\ndiff --git a/bun.lock b/bun.lock\n--- a/bun.lock\n+++ b/bun.lock\n@@ -1,1 +1,1 @@\n-old\n+new\n";

    fn hunk(key: &str, path: &str, verdict: HunkVerdict) -> ReviewHunk {
        ReviewHunk {
            key: key.into(),
            path: path.into(),
            verdict,
            patch: "@@ -1,1 +1,2 @@\n const a = 1;\n+const b = 2;\n".into(),
            ..ReviewHunk::default()
        }
    }

    fn sample_review() -> HunkReview {
        HunkReview {
            hunks: vec![
                hunk("a1", "pay.ts", HunkVerdict::Review),
                hunk("a2", "pay.ts", HunkVerdict::Skim),
                hunk("a3", "pay.ts", HunkVerdict::Review),
                hunk("b1", "report.ts", HunkVerdict::Review),
                hunk("u1", "logic.ts", HunkVerdict::Unranked),
                hunk("m1", "readme.md", HunkVerdict::Mechanical),
            ],
            stories: vec![ReviewStory {
                id: "story-1".into(),
                hunk_keys: ["a1", "a2", "a3", "b1"].map(String::from).to_vec(),
                ..ReviewStory::default()
            }],
            ..HunkReview::default()
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| v.to_string()).collect()
    }

    #[test]
    fn format_count_adds_thousands_separators() {
        assert_eq!(format_count(1240), "1,240");
        assert_eq!(format_count(7), "7");
        assert_eq!(format_count(0), "0");
        assert_eq!(format_count(1_234_567), "1,234,567");
    }

    #[test]
    fn tier_labels_are_human_copy() {
        assert_eq!(tier_label(ReviewTier::MustReview), "Must Review");
        assert_eq!(tier_label(ReviewTier::LowPriority), "Low Priority");
    }

    #[test]
    fn split_path_separates_directory_and_filename() {
        assert_eq!(split_path("src/lib/a.ts"), ("src/lib/", "a.ts"));
        assert_eq!(split_path("README.md"), ("", "README.md"));
    }

    #[test]
    fn parsed_file_key_prefers_the_new_path() {
        let mut file = parse_hunk_patch("b.ts", "@@ -1 +1 @@\n-a\n+b\n").unwrap();
        file.display_path = "a.ts → b.ts".into();
        assert_eq!(parsed_file_key(&file), "b.ts");
        file.new_path.clear();
        file.display_path = "a.ts".into();
        assert_eq!(parsed_file_key(&file), "a.ts");
    }

    #[test]
    fn stories_show_only_hunks_to_review_grouped_by_file() {
        let layout = build_review_layout(&sample_review());
        let story = &layout.stories[0];
        let groups: Vec<_> = story
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.hunks.as_slice()))
            .collect();
        assert_eq!(groups, [("pay.ts", &[0, 2][..]), ("report.ts", &[3][..])]);
        assert_eq!(story.rest, [1]);
        assert_eq!((story.review_count, story.total), (3, 4));
    }

    #[test]
    fn every_hunk_appears_exactly_once() {
        let review = sample_review();
        let layout = build_review_layout(&review);
        let mut shown = layout.to_review.clone();
        shown.extend(layout.stories.iter().flat_map(|s| &s.rest));
        shown.extend(layout.unranked.iter().chain(&layout.more));
        shown.sort_unstable();
        assert_eq!(shown, [0, 1, 2, 3, 4, 5]);
        assert_eq!(layout.unranked, [4]);
        assert_eq!(layout.more, [5]);
        assert_eq!(layout.total, 6);
        assert_eq!(review_hunk_count(&review), 3);
    }

    #[test]
    fn a_hunk_patch_renders_on_its_own() {
        let patch = &sample_review().hunks[0].patch;
        let parsed = parse_hunk_patch("src/a.ts", patch).unwrap();
        assert_eq!(parsed.new_path, "src/a.ts");
        assert_eq!(parsed.additions, 1);
        assert!(parse_hunk_patch("src/a.ts", "").is_none());
    }

    #[test]
    fn toggle_reviewed_path_adds_and_removes() {
        let added = toggle_reviewed_path(&strings(&["a"]), "b");
        assert_eq!(added, ["a", "b"]);
        assert_eq!(toggle_reviewed_path(&added, "a"), ["b"]);
    }

    #[test]
    fn hunk_ticks_leave_the_rest_of_the_file_alone() {
        let hunks = [("a1", "pay.ts"), ("a2", "pay.ts"), ("b1", "report.ts")]
            .map(|(key, path)| hunk(key, path, HunkVerdict::Review));
        let after_toggle = |reviewed: &[String]| {
            let next = toggle_reviewed_hunk(reviewed, &hunks[0], &hunks);
            let next: HashSet<String> = next.into_iter().collect();
            hunks.each_ref().map(|h| is_hunk_reviewed(&next, h))
        };
        assert_eq!(after_toggle(&[]), [true, false, false]);
        assert_eq!(after_toggle(&strings(&["pay.ts"])), [false, true, false]);
    }

    fn filtered(
        guide: &[(&str, ReviewTier)],
        filter: DiffTierFilter,
        reviewed: &[&str],
    ) -> Vec<String> {
        let guide = guide
            .iter()
            .map(|(path, tier)| {
                let file = ChangeGuideFile {
                    path: path.to_string(),
                    tier: *tier,
                    ..ChangeGuideFile::default()
                };
                (path.to_string(), file)
            })
            .collect();
        let reviewed = strings(reviewed).into_iter().collect();
        let files = parse_unified_diff(RAW_DIFF, &[], false);
        filter_files_by_tier(&files, &guide, filter, &reviewed)
            .into_iter()
            .map(|file| parsed_file_key(file).to_string())
            .collect()
    }

    const GUIDE: [(&str, ReviewTier); 3] = [
        ("src/a.ts", ReviewTier::MustReview),
        ("old/name.ts", ReviewTier::Skim),
        ("bun.lock", ReviewTier::LowPriority),
    ];

    #[test]
    fn all_keeps_every_file() {
        assert_eq!(
            filtered(&GUIDE, DiffTierFilter::All, &[]),
            ["src/a.ts", "new/name.ts", "bun.lock"]
        );
    }

    #[test]
    fn hide_low_priority_falls_back_to_old_path_metadata() {
        assert_eq!(
            filtered(&GUIDE, DiffTierFilter::HideLowPriority, &[]),
            ["src/a.ts", "new/name.ts"]
        );
    }

    #[test]
    fn worth_review_also_drops_reviewed_files() {
        assert_eq!(
            filtered(&GUIDE, DiffTierFilter::WorthReview, &["src/a.ts"]),
            ["new/name.ts"]
        );
    }

    #[test]
    fn files_missing_from_the_guide_stay_visible() {
        assert_eq!(filtered(&[], DiffTierFilter::WorthReview, &[]).len(), 3);
    }

    #[test]
    fn step_index_starts_at_the_edges_and_clamps() {
        assert_eq!(step_index(None, 1, 3), Some(0));
        assert_eq!(step_index(None, -1, 3), Some(2));
        assert_eq!(step_index(Some(0), -1, 3), Some(0));
        assert_eq!(step_index(Some(2), 1, 3), Some(2));
        assert_eq!(step_index(Some(1), 1, 3), Some(2));
        assert_eq!(step_index(Some(0), 1, 0), None);
    }
}
