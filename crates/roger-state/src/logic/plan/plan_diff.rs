use super::plan_card::{normalize_plan_heading, parse_plan_sections, PlanSection};
use super::text::{
    collapse_and_trim, divider_cells, is_blank, is_fence_line, is_list_item, is_rule, is_space,
    lcs, normalize_newlines, parse_timestamp_ms, trim, trim_start, DiffOp, FenceLine, FenceTracker,
};
use roger_protocol::{
    OrchArtifact, OrchDecision, OrchPlanChangePassage, OrchPlanChangeSection, PlanChangeKind,
    PlanChangeSectionStatus,
};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanRevision<'a> {
    pub previous: Option<&'a OrchArtifact>,
    pub version: usize,
    pub previous_version: Option<usize>,
    pub total_versions: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordChange {
    Same,
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordSegment {
    pub change: WordChange,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanDiffBlock {
    Unchanged(String),
    Added(String),
    Removed(String),
    Modified {
        old_text: String,
        new_text: String,
        words: Vec<WordSegment>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanSectionStatus {
    Unchanged,
    Updated,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanDiffSection {
    pub id: String,
    pub slug: String,
    pub level: usize,
    pub heading: String,
    pub previous_heading: Option<String>,
    pub status: PlanSectionStatus,
    pub blocks: Vec<PlanDiffBlock>,
    pub body: String,
    pub previous_body: Option<String>,
    pub additions: usize,
    pub deletions: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlanDiffSummary {
    pub updated_sections: usize,
    pub added_sections: usize,
    pub removed_sections: usize,
    pub additions: usize,
    pub deletions: usize,
}

impl PlanDiffSummary {
    pub fn changed_sections(&self) -> usize {
        self.updated_sections + self.added_sections + self.removed_sections
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanDiff {
    pub sections: Vec<PlanDiffSection>,
    pub summary: PlanDiffSummary,
}

impl PlanDiff {
    pub fn has_diff(&self) -> bool {
        self.summary.changed_sections() > 0
    }
}

/// Pairs a plan with the version the user last reviewed: the newest earlier one on a resolved plan
/// decision, else the one just before it.
pub fn find_plan_revision<'a>(
    task_artifacts: &'a [OrchArtifact],
    current: &'a OrchArtifact,
    decisions: &[OrchDecision],
) -> PlanRevision<'a> {
    let mut versions: Vec<&OrchArtifact> = task_artifacts
        .iter()
        .filter(|a| a.kind == "spec" || (current.kind == "doc" && a.kind == "doc"))
        .filter(|a| a.content.as_deref().is_some_and(|text| !is_blank(text)))
        .collect();
    versions.sort_by_cached_key(|a| (parse_timestamp_ms(&a.created_at), a.created_at.as_str()));
    let index = match versions.iter().position(|a| a.id == current.id) {
        Some(index) => index,
        None => {
            versions.push(current);
            versions.len() - 1
        }
    };

    let reviewed: HashSet<&str> = decisions
        .iter()
        .filter(|d| d.kind == "plan" && d.status == "resolved")
        .map(|d| d.id.as_str())
        .collect();
    let decision_of = |a: &'a OrchArtifact| a.decision_id.as_deref().filter(|id| !id.is_empty());
    let earlier = || {
        (0..index).rev().filter(|at| {
            let decision = decision_of(current);
            decision.is_none() || decision_of(versions[*at]) != decision
        })
    };
    let previous = earlier()
        .find(|at| decision_of(versions[*at]).is_some_and(|id| reviewed.contains(id)))
        .or_else(|| earlier().next());
    PlanRevision {
        previous: previous.map(|at| versions[at]),
        version: index + 1,
        previous_version: previous.map(|at| at + 1),
        total_versions: versions.len(),
    }
}

/// Splits a section body into paragraphs, single list items and code fences.
pub fn split_markdown_blocks(body: &str) -> Vec<String> {
    fn flush(buffer: &mut Vec<&str>, blocks: &mut Vec<String>) {
        let text = buffer.join("\n");
        if !is_blank(&text) {
            blocks.push(trim(&text).to_string());
        }
        buffer.clear();
    }

    let body = normalize_newlines(body);
    let mut blocks = Vec::new();
    let mut buffer: Vec<&str> = Vec::new();
    let mut fences = FenceTracker::default();
    for line in trim(&body).split('\n') {
        let trimmed = trim(line);
        match fences.step(trimmed) {
            FenceLine::Outside => {}
            FenceLine::Opens => {
                flush(&mut buffer, &mut blocks);
                buffer.push(line);
                continue;
            }
            FenceLine::Inside => {
                buffer.push(line);
                continue;
            }
            FenceLine::Closes => {
                buffer.push(line);
                flush(&mut buffer, &mut blocks);
                continue;
            }
        }
        if trimmed.is_empty() {
            flush(&mut buffer, &mut blocks);
            continue;
        }
        if is_list_item(line) {
            flush(&mut buffer, &mut blocks);
            buffer.push(line);
            continue;
        }
        let in_list_item = buffer.first().is_some_and(|first| is_list_item(first));
        let indented = line.chars().take(2).all(is_space);
        if in_list_item && indented {
            buffer.push(line);
            continue;
        }
        if is_rule(trimmed) {
            flush(&mut buffer, &mut blocks);
            continue;
        }
        if in_list_item {
            flush(&mut buffer, &mut blocks);
        }
        buffer.push(line);
    }
    flush(&mut buffer, &mut blocks);
    blocks
}

fn strip_bold(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find("**") {
        let inner = &rest[open + 2..];
        match bold_len(inner) {
            Some(len) => {
                out.push_str(&rest[..open]);
                out.push_str(&inner[..len]);
                rest = &inner[len + 2..];
            }
            None => {
                out.push_str(&rest[..open + 1]);
                rest = &rest[open + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Length of bold text up to its closing `**`. It starts and ends with a non-space character.
fn bold_len(inner: &str) -> Option<usize> {
    let first = inner.chars().next().filter(|c| !is_space(*c))?.len_utf8();
    let mut chars = inner.char_indices().skip(1);
    let longer = chars.find_map(|(at, c)| {
        let end = at + c.len_utf8();
        (!is_space(c) && inner[end..].starts_with("**")).then_some(end)
    });
    longer.or_else(|| inner[first..].starts_with("**").then_some(first))
}

fn normalize_line(line: &str) -> String {
    if divider_cells(line).is_some_and(|cells| cells >= 2) {
        return "|-|".to_string();
    }
    let content = trim_start(line);
    let digits = content.len()
        - content
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .len();
    let after_mark = content.get(digits + 1..).unwrap_or_default();
    let is_item = after_mark.starts_with(is_space);
    let line = if is_item && digits == 0 && content.starts_with(['*', '+']) {
        format!("-{after_mark}")
    } else if is_item && digits > 0 && content[digits..].starts_with(')') {
        format!("{}.{after_mark}", &content[..digits])
    } else {
        content.to_string()
    };
    let line = strip_bold(&line);
    if line.starts_with('|') {
        line.split('|').map(trim).collect::<Vec<_>>().join("|")
    } else {
        line
    }
}

/// Reduces a block to its content, so re-wrapping or restyling Markdown is not a change.
fn normalize_for_compare(text: &str) -> String {
    if is_fence_line(trim_start(text)) {
        return collapse_and_trim(text);
    }
    let lines: Vec<String> = text.split('\n').map(normalize_line).collect();
    collapse_and_trim(&lines.join("\n"))
}

fn word_set(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .split(|c: char| {
            !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '/' | '`' | '-'))
        })
        .filter(|word| word.len() >= 2)
        .map(str::to_string)
        .collect()
}

fn dice_similarity(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    (2 * a.intersection(b).count()) as f64 / (a.len() + b.len()) as f64
}

/// Splits text into words, whitespace runs and whole inline code spans.
fn tokenize_words(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        let code_len = rest
            .strip_prefix('`')
            .and_then(|inner| inner.find('`'))
            .filter(|len| *len > 0)
            .map(|len| len + 2);
        let len = code_len.unwrap_or_else(|| {
            rest.find(|c| is_space(c) != is_space(first))
                .unwrap_or(rest.len())
        });
        tokens.push(&rest[..len]);
        rest = &rest[len..];
    }
    tokens
}

// why: the word diff is quadratic, so very large blocks are shown as replaced instead.
const MAX_WORD_DIFF_CELLS: usize = 160_000;

/// Word-level diff with neighbouring words of the same kind joined.
pub fn diff_words(old_text: &str, new_text: &str) -> Vec<WordSegment> {
    let (old, new) = (tokenize_words(old_text), tokenize_words(new_text));
    if old.len() * new.len() > MAX_WORD_DIFF_CELLS {
        return [
            (WordChange::Removed, old_text),
            (WordChange::Added, new_text),
        ]
        .map(|(change, text)| WordSegment {
            change,
            text: text.to_string(),
        })
        .into();
    }
    let mut segments: Vec<WordSegment> = Vec::new();
    for op in lcs(&old, &new) {
        let (change, text) = match op {
            DiffOp::Eq(i, _) => (WordChange::Same, old[i]),
            DiffOp::Del(i) => (WordChange::Removed, old[i]),
            DiffOp::Add(j) => (WordChange::Added, new[j]),
        };
        match segments.last_mut() {
            Some(last) if last.change == change => last.text.push_str(text),
            _ => segments.push(WordSegment {
                change,
                text: text.to_string(),
            }),
        }
    }
    segments
}

const MIN_BLOCK_SIMILARITY: f64 = 0.32;
const MIN_RENAME_SIMILARITY: f64 = 0.58;

/// The most similar unused candidate, if any is similar at all.
fn most_similar<'a>(
    words: &HashSet<String>,
    candidates: impl Iterator<Item = (usize, &'a HashSet<String>)>,
) -> Option<(usize, f64)> {
    let mut best = None;
    let mut best_similarity = 0.0;
    for (at, candidate) in candidates {
        let similarity = dice_similarity(words, candidate);
        if similarity > best_similarity {
            best_similarity = similarity;
            best = Some((at, similarity));
        }
    }
    best
}

/// Pairs removed blocks with the added ones that replaced them.
fn push_replaced_blocks(out: &mut Vec<PlanDiffBlock>, removed: &[&String], added: &[&String]) {
    let added_words: Vec<_> = added.iter().map(|text| word_set(text)).collect();
    let mut used = vec![false; added.len()];
    let one_for_one = removed.len() == 1 && added.len() == 1;
    for old in removed {
        let unused = added_words.iter().enumerate().filter(|(at, _)| !used[*at]);
        let pair = most_similar(&word_set(old), unused)
            .filter(|(_, similarity)| *similarity >= MIN_BLOCK_SIMILARITY || one_for_one);
        out.push(match pair {
            Some((at, _)) => {
                used[at] = true;
                PlanDiffBlock::Modified {
                    old_text: old.to_string(),
                    new_text: added[at].to_string(),
                    words: diff_words(old, added[at]),
                }
            }
            None => PlanDiffBlock::Removed(old.to_string()),
        });
    }
    let unpaired = added.iter().zip(&used).filter(|(_, used)| !**used);
    out.extend(unpaired.map(|(text, _)| PlanDiffBlock::Added(text.to_string())));
}

fn diff_blocks(old: &[String], new: &[String]) -> Vec<PlanDiffBlock> {
    let old_keys: Vec<_> = old.iter().map(|text| normalize_for_compare(text)).collect();
    let new_keys: Vec<_> = new.iter().map(|text| normalize_for_compare(text)).collect();
    let mut out = Vec::new();
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for op in lcs(&old_keys, &new_keys) {
        match op {
            DiffOp::Eq(_, j) => {
                push_replaced_blocks(&mut out, &removed, &added);
                removed.clear();
                added.clear();
                out.push(PlanDiffBlock::Unchanged(new[j].clone()));
            }
            DiffOp::Del(i) => removed.push(&old[i]),
            DiffOp::Add(j) => added.push(&new[j]),
        }
    }
    push_replaced_blocks(&mut out, &removed, &added);
    out
}

fn section_key(section: &PlanSection) -> String {
    let key = normalize_plan_heading(&section.heading);
    if key.is_empty() {
        section.slug.clone()
    } else {
        key
    }
}

fn diff_section(
    section: PlanSection,
    previous: Option<&PlanSection>,
    status: PlanSectionStatus,
    blocks: Vec<PlanDiffBlock>,
) -> PlanDiffSection {
    let count = |pred: fn(&PlanDiffBlock) -> bool| blocks.iter().filter(|b| pred(b)).count();
    let mut additions =
        count(|b| matches!(b, PlanDiffBlock::Added(_) | PlanDiffBlock::Modified { .. }));
    let mut deletions = count(|b| {
        matches!(
            b,
            PlanDiffBlock::Removed(_) | PlanDiffBlock::Modified { .. }
        )
    });
    match status {
        PlanSectionStatus::Added => additions = additions.max(1),
        PlanSectionStatus::Removed => deletions = deletions.max(1),
        PlanSectionStatus::Unchanged | PlanSectionStatus::Updated => {}
    }
    PlanDiffSection {
        id: section.id,
        slug: section.slug,
        level: section.level,
        heading: section.heading,
        previous_heading: previous.map(|p| p.heading.clone()),
        status,
        blocks,
        body: section.body,
        previous_body: previous.map(|p| p.body.clone()),
        additions,
        deletions,
    }
}

/// Section, block and word diff between two versions of a plan. Without a previous version every
/// section is unchanged. This is quadratic in the number of blocks: keep the result, and do not
/// call it per frame.
pub fn diff_plan_documents(
    previous_markdown: Option<&str>,
    current_markdown: &str,
    header_title: Option<&str>,
) -> PlanDiff {
    let current = parse_plan_sections(current_markdown, header_title);
    let Some(previous_markdown) = previous_markdown.filter(|text| !is_blank(text)) else {
        let sections = current.into_iter().map(|section| {
            let blocks = split_markdown_blocks(&section.body);
            let blocks = blocks.into_iter().map(PlanDiffBlock::Unchanged).collect();
            diff_section(section, None, PlanSectionStatus::Unchanged, blocks)
        });
        return PlanDiff {
            sections: sections.collect(),
            summary: PlanDiffSummary::default(),
        };
    };

    let previous = parse_plan_sections(previous_markdown, header_title);
    let previous_words: Vec<_> = previous.iter().map(|s| word_set(&s.body)).collect();
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (at, section) in previous.iter().enumerate() {
        by_key.entry(section_key(section)).or_default().push(at);
    }

    let mut matched = vec![false; previous.len()];
    let mut sections = Vec::with_capacity(current.len());
    for section in current {
        let same_heading = by_key
            .get(&section_key(&section))
            .and_then(|pool| pool.iter().copied().find(|at| !matched[*at]));
        // why: a heading without a body is no evidence of a rename, and empty bodies look alike.
        let renamed = || {
            let unmatched = previous_words
                .iter()
                .enumerate()
                .filter(|(at, _)| !matched[*at]);
            most_similar(&word_set(&section.body), unmatched)
                .filter(|(_, similarity)| *similarity >= MIN_RENAME_SIMILARITY)
                .map(|(at, _)| at)
        };
        let found = match same_heading {
            None if !section.body.is_empty() => renamed(),
            found => found,
        };

        let blocks = split_markdown_blocks(&section.body);
        let Some(at) = found else {
            let blocks = blocks.into_iter().map(PlanDiffBlock::Added).collect();
            sections.push(diff_section(
                section,
                None,
                PlanSectionStatus::Added,
                blocks,
            ));
            continue;
        };
        matched[at] = true;
        let before = &previous[at];
        let blocks = diff_blocks(&split_markdown_blocks(&before.body), &blocks);
        let unchanged = blocks
            .iter()
            .all(|block| matches!(block, PlanDiffBlock::Unchanged(_)))
            && normalize_plan_heading(&before.heading) == normalize_plan_heading(&section.heading);
        let status = if unchanged {
            PlanSectionStatus::Unchanged
        } else {
            PlanSectionStatus::Updated
        };
        sections.push(diff_section(section, Some(before), status, blocks));
    }

    let removed = previous
        .iter()
        .zip(&matched)
        .filter(|(_, matched)| !**matched);
    for (before, _) in removed {
        let blocks = split_markdown_blocks(&before.body);
        let blocks = blocks.into_iter().map(PlanDiffBlock::Removed).collect();
        let section = PlanSection {
            id: format!("removed-{}", before.id),
            body: String::new(),
            ..before.clone()
        };
        sections.push(diff_section(
            section,
            Some(before),
            PlanSectionStatus::Removed,
            blocks,
        ));
    }

    let mut summary = PlanDiffSummary::default();
    for section in &sections {
        match section.status {
            PlanSectionStatus::Unchanged => {}
            PlanSectionStatus::Updated => summary.updated_sections += 1,
            PlanSectionStatus::Added => summary.added_sections += 1,
            PlanSectionStatus::Removed => summary.removed_sections += 1,
        }
        summary.additions += section.additions;
        summary.deletions += section.deletions;
    }
    PlanDiff { sections, summary }
}

fn change_passage(block: &PlanDiffBlock) -> Option<OrchPlanChangePassage> {
    let (kind, before, after) = match block {
        PlanDiffBlock::Unchanged(_) => return None,
        PlanDiffBlock::Added(text) => (PlanChangeKind::Added, None, Some(text)),
        PlanDiffBlock::Removed(text) => (PlanChangeKind::Removed, Some(text), None),
        PlanDiffBlock::Modified {
            old_text, new_text, ..
        } => (PlanChangeKind::Changed, Some(old_text), Some(new_text)),
    };
    Some(OrchPlanChangePassage {
        kind,
        before: before.cloned(),
        after: after.cloned(),
    })
}

/// The changes of a diff as the backend summarises them. Unchanged text is left out.
pub fn build_plan_change_payload(diff: &PlanDiff) -> Vec<OrchPlanChangeSection> {
    let changed = diff.sections.iter().filter_map(|section| {
        let status = match section.status {
            PlanSectionStatus::Unchanged => return None,
            PlanSectionStatus::Updated => PlanChangeSectionStatus::Updated,
            PlanSectionStatus::Added => PlanChangeSectionStatus::Added,
            PlanSectionStatus::Removed => PlanChangeSectionStatus::Removed,
        };
        let heading = normalize_plan_heading(&section.heading);
        let renamed_from = section
            .previous_heading
            .clone()
            .filter(|previous| normalize_plan_heading(previous) != heading);
        Some(OrchPlanChangeSection {
            section: section.heading.clone(),
            previous_section: renamed_from,
            status,
            passages: section.blocks.iter().filter_map(change_passage).collect(),
        })
    });
    changed.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str, decision: &str, content: &str, minute: u32) -> OrchArtifact {
        OrchArtifact {
            id: id.to_string(),
            kind: "spec".to_string(),
            decision_id: Some(decision.to_string()),
            content: Some(content.to_string()),
            created_at: format!("2026-12-20T10:{minute:02}:00Z"),
            ..OrchArtifact::default()
        }
    }

    fn plan(id: &str, status: &str) -> OrchDecision {
        OrchDecision {
            id: id.to_string(),
            kind: "plan".to_string(),
            status: status.to_string(),
            ..OrchDecision::default()
        }
    }

    fn statuses(diff: &PlanDiff) -> Vec<(&str, PlanSectionStatus)> {
        diff.sections
            .iter()
            .map(|s| (s.heading.as_str(), s.status))
            .collect()
    }

    fn section<'a>(diff: &'a PlanDiff, heading: &str) -> &'a PlanDiffSection {
        diff.sections.iter().find(|s| s.heading == heading).unwrap()
    }

    #[test]
    fn pairs_each_version_with_the_one_reviewed_before_it() {
        let artifacts = [
            spec("spec_v3", "dec_3", "## Overview\nFinal text", 10),
            spec("spec_v2", "dec_2", "## Overview\nNew text", 5),
            spec("spec_v1", "dec_1", "## Overview\nOld text", 0),
        ];
        let decisions = [
            plan("dec_1", "resolved"),
            plan("dec_2", "resolved"),
            plan("dec_3", "pending"),
        ];
        let [v3, v2, v1] = &artifacts;

        let first = find_plan_revision(&artifacts[2..], v1, &decisions);
        assert_eq!((first.version, first.previous), (1, None));
        let second = find_plan_revision(&artifacts[1..], v2, &decisions);
        assert_eq!((second.version, second.previous), (2, Some(v1)));
        let third = find_plan_revision(&artifacts, v3, &decisions);
        assert_eq!((third.version, third.previous), (3, Some(v2)));
        assert_eq!(third.total_versions, 3);
    }

    #[test]
    fn reports_the_real_previous_version_when_a_draft_was_never_answered() {
        let drafts = [1, 2, 3].map(|n| {
            spec(
                &format!("spec_v{n}"),
                &format!("dec_{n}"),
                &format!("## Overview\nDraft {n}"),
                n,
            )
        });
        let decisions = [
            plan("dec_1", "resolved"),
            plan("dec_2", "pending"),
            plan("dec_3", "pending"),
        ];
        let revision = find_plan_revision(&drafts, &drafts[2], &decisions);
        assert_eq!(revision.version, 3);
        assert_eq!(revision.previous, Some(&drafts[0]));
        assert_eq!(revision.previous_version, Some(1));
        assert_eq!(
            find_plan_revision(&drafts[..1], &drafts[0], &decisions).previous_version,
            None
        );
    }

    #[test]
    fn diffs_sections_blocks_and_words() {
        let diff = diff_plan_documents(
            Some("## Overview\nKeep telemetry units consistent.\n\n## 1. Icons\nReplace all 32 icons on a 20x20 grid.\n\n## 2. Old Section\nLegacy cleanup step."),
            "## Overview\nKeep telemetry units consistent.\n\n## 1. Icons\nRefresh only 9 misaligned icons on a 16x16 grid.\n\n## 3. Regression Tests\n- Add unit tests for 14 legacy aliases.\n- Run bun run lint before merging.",
            None,
        );
        assert!(diff.has_diff());
        assert_eq!(diff.summary.updated_sections, 1);
        assert_eq!(diff.summary.added_sections, 1);
        assert_eq!(diff.summary.removed_sections, 1);
        assert_eq!(diff.summary.changed_sections(), 3);

        let overview = section(&diff, "Overview");
        assert_eq!(overview.status, PlanSectionStatus::Unchanged);
        assert_eq!(overview.previous_heading.as_deref(), Some("Overview"));
        assert_eq!(
            overview.previous_body.as_deref(),
            Some("Keep telemetry units consistent.")
        );
        assert_eq!(overview.body, "Keep telemetry units consistent.");

        let icons = section(&diff, "1. Icons");
        assert_eq!(icons.status, PlanSectionStatus::Updated);
        assert_eq!(icons.previous_heading.as_deref(), Some("1. Icons"));
        assert_eq!(
            icons.previous_body.as_deref(),
            Some("Replace all 32 icons on a 20x20 grid.")
        );
        assert_eq!(
            icons.body,
            "Refresh only 9 misaligned icons on a 16x16 grid."
        );
        let [PlanDiffBlock::Modified { words, .. }] = icons.blocks.as_slice() else {
            panic!("expected one modified block, got {:?}", icons.blocks);
        };
        let text = |change| -> String {
            words
                .iter()
                .filter(|w| w.change == change)
                .map(|w| w.text.as_str())
                .collect()
        };
        assert!(text(WordChange::Removed).contains("32"));
        assert!(text(WordChange::Added).contains('9'));

        let added = section(&diff, "3. Regression Tests");
        assert_eq!(added.status, PlanSectionStatus::Added);
        assert_eq!(added.previous_heading, None);
        assert_eq!(added.previous_body, None);
        assert!(added.body.contains("Add unit tests"));
        assert_eq!(added.blocks.len(), 2);

        let removed = section(&diff, "2. Old Section");
        assert_eq!(removed.status, PlanSectionStatus::Removed);
        assert_eq!(removed.id, "removed-plan-sec-old-section");
        assert_eq!(removed.previous_heading.as_deref(), Some("2. Old Section"));
        assert_eq!(
            removed.previous_body.as_deref(),
            Some("Legacy cleanup step.")
        );
        assert_eq!(removed.body, "");
    }

    #[test]
    fn a_first_version_is_all_unchanged() {
        let diff = diff_plan_documents(None, "## A\nText.\n## B", None);
        assert!(!diff.has_diff());
        assert_eq!(
            statuses(&diff),
            [
                ("A", PlanSectionStatus::Unchanged),
                ("B", PlanSectionStatus::Unchanged)
            ]
        );
        assert_eq!(diff.sections[0].previous_heading, None);
    }

    #[test]
    fn strips_the_repeated_title_from_both_versions() {
        let title = "Plan: Linear Feature Parity in Orchestrator";
        let diff = diff_plan_documents(
            Some("# Plan: Linear Feature Parity in Orchestrator\n\n## Parity Audit\nInitial audit notes."),
            "# Plan: Linear Feature Parity in Orchestrator\n\n## Parity Audit\nUpdated audit notes with Linear Projects scope.",
            Some(title),
        );
        assert_eq!(
            statuses(&diff),
            [("Parity Audit", PlanSectionStatus::Updated)]
        );
        assert_eq!(diff.summary.removed_sections, 0);
    }

    #[test]
    fn ignores_whitespace_and_formatting_noise() {
        let diff = diff_plan_documents(
            Some("## 1. Scope\nHide the site behind\na **coming-soon** page.\n\n* First item\n* Second item\n\n1) Ship it\n\n## Settings\n| Key | Value |\n|---|---|\n| mode | on |"),
            "## 2. Scope\n\nHide the site   behind a coming-soon page.  \n\n- First item\n\n- Second item\n\n1. Ship it\n\n## Settings\n| Key  | Value |\n| :--- | ----- |\n| mode | on    |",
            None,
        );
        assert_eq!(
            statuses(&diff),
            [
                ("2. Scope", PlanSectionStatus::Unchanged),
                ("Settings", PlanSectionStatus::Unchanged)
            ]
        );
        assert!(!diff.has_diff());
    }

    #[test]
    fn flags_edits_inside_lists_tables_and_code() {
        let doc = |item: &str, cell: &str, code: &str| {
            format!("## List\n- {item}\n## Table\n| Key | Value |\n|---|---|\n| mode | {cell} |\n## Code\n```ts\n{code}\n```\n## Same\nUntouched.")
        };
        let diff = diff_plan_documents(
            Some(&doc("one", "on", "a ** b")),
            &doc("two", "off", "a * b"),
            None,
        );
        assert_eq!(
            statuses(&diff),
            [
                ("List", PlanSectionStatus::Updated),
                ("Table", PlanSectionStatus::Updated),
                ("Code", PlanSectionStatus::Updated),
                ("Same", PlanSectionStatus::Unchanged)
            ]
        );
    }

    #[test]
    fn never_pairs_bodyless_headings_as_a_rename() {
        let diff = diff_plan_documents(
            Some("## Cases\n### Login\nSame text."),
            "## Design\n### Login\nSame text.",
            None,
        );
        assert_eq!(
            statuses(&diff),
            [
                ("Design", PlanSectionStatus::Added),
                ("Login", PlanSectionStatus::Unchanged),
                ("Cases", PlanSectionStatus::Removed)
            ]
        );
    }

    #[test]
    fn word_diffs_join_neighbouring_edits() {
        let words = diff_words(
            "Use static map for aliases",
            "Use frozen static table for aliases",
        );
        let has = |change, text: &str| {
            words
                .iter()
                .any(|w| w.change == change && w.text.contains(text))
        };
        assert!(has(WordChange::Removed, "map"));
        assert!(has(WordChange::Added, "table"));
        assert_eq!(
            tokenize_words("a `b c`d  é"),
            ["a", " ", "`b c`", "d", "  ", "é"]
        );
    }

    #[test]
    fn strips_bold_like_the_markdown_renderer() {
        assert_eq!(strip_bold("a **b c** d **é** ** x **"), "a b c d é ** x **");
        assert_eq!(strip_bold("**"), "**");
    }

    const V1: &str = "## Overview\nUntouched overview.\n\n## Icons\n- Keep the toolbar glyphs.\n- Replace all 32 icons on a 20x20 grid.\n- Drop the legacy sprite sheet entirely.\n\n## Links\nDownload links point at the release bucket for every platform build.\n\n## Old Section\nLegacy cleanup step.";
    const V2: &str = "## Overview\nUntouched overview.\n\n## Icons\n- Keep the toolbar glyphs.\n- Replace only 9 icons on a 16x16 grid.\n\n## Download links\nDownload links point at the release bucket for every platform build.\n\n## Rollout\nShip behind a flag.";

    #[test]
    fn payload_maps_every_kind_of_change() {
        let passage = |kind, before: Option<&str>, after: Option<&str>| OrchPlanChangePassage {
            kind,
            before: before.map(str::to_string),
            after: after.map(str::to_string),
        };
        let changed =
            |section: &str, previous: Option<&str>, status, passages| OrchPlanChangeSection {
                section: section.to_string(),
                previous_section: previous.map(str::to_string),
                status,
                passages,
            };
        assert_eq!(
            build_plan_change_payload(&diff_plan_documents(Some(V1), V2, None)),
            [
                changed(
                    "Icons",
                    None,
                    PlanChangeSectionStatus::Updated,
                    vec![
                        passage(
                            PlanChangeKind::Changed,
                            Some("- Replace all 32 icons on a 20x20 grid."),
                            Some("- Replace only 9 icons on a 16x16 grid.")
                        ),
                        passage(
                            PlanChangeKind::Removed,
                            Some("- Drop the legacy sprite sheet entirely."),
                            None
                        ),
                    ]
                ),
                changed(
                    "Download links",
                    Some("Links"),
                    PlanChangeSectionStatus::Updated,
                    vec![]
                ),
                changed(
                    "Rollout",
                    None,
                    PlanChangeSectionStatus::Added,
                    vec![passage(
                        PlanChangeKind::Added,
                        None,
                        Some("Ship behind a flag.")
                    )]
                ),
                changed(
                    "Old Section",
                    None,
                    PlanChangeSectionStatus::Removed,
                    vec![passage(
                        PlanChangeKind::Removed,
                        Some("Legacy cleanup step."),
                        None
                    )]
                ),
            ]
        );
    }

    #[test]
    fn payload_leaves_out_unchanged_text() {
        let payload = build_plan_change_payload(&diff_plan_documents(Some(V1), V2, None));
        let json = serde_json::to_string(&payload).unwrap();
        for text in [
            "Untouched overview",
            "Keep the toolbar glyphs",
            "release bucket",
        ] {
            assert!(!json.contains(text));
        }
        assert!(build_plan_change_payload(&diff_plan_documents(Some(V1), V1, None)).is_empty());
    }
}
