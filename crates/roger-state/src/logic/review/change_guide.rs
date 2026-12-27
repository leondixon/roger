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

pub fn split_path(path: &str) -> (&str, &str) {
    path.split_at(path.rfind('/').map_or(0, |at| at + 1))
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewFileGroup {
    pub path: String,
    pub hunks: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewStoryLayout {
    pub files: Vec<ReviewFileGroup>,
    pub rest: Vec<usize>,
    pub review_count: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewLayout {
    pub stories: Vec<ReviewStoryLayout>,
    pub unranked: Vec<usize>,
    pub more: Vec<usize>,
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

/// why: ticking a whole file in the Diff tab counts for each of its hunks.
pub fn is_hunk_reviewed(reviewed: &HashSet<String>, hunk: &ReviewHunk) -> bool {
    reviewed.contains(&hunk.key) || reviewed.contains(&hunk.path)
}

/// why: unticking one hunk of a file ticked as a whole must keep its other hunks reviewed.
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

pub fn step_index(current: Option<usize>, delta: isize, len: usize) -> Option<usize> {
    let last = len.checked_sub(1)?;
    Some(match current {
        Some(current) => current.saturating_add_signed(delta).min(last),
        None if delta >= 0 => 0,
        None => last,
    })
}
