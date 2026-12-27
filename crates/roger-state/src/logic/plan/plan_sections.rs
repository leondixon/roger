use super::plan_card::{normalize_plan_heading, significant_tokens, slugify_plan_heading};
use super::plan_diff::{PlanDiffSection, PlanSectionStatus};
use super::text::{
    heading as parse_heading, is_blank, non_empty, normalize_newlines, trim, utf16_prefix,
    FenceLine, FenceTracker,
};
use roger_protocol::OrchDecisionQuestion;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSubsection {
    pub id: String,
    pub slug: String,
    pub heading: String,
    pub previous_heading: Option<String>,
    pub status: PlanSectionStatus,
    pub body: String,
    pub previous_body: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanContextSection {
    pub id: String,
    pub display_section_id: String,
    pub heading: String,
    pub parent_heading: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanDisplaySection {
    pub id: String,
    pub slug: String,
    pub heading: String,
    pub previous_heading: Option<String>,
    pub status: PlanSectionStatus,
    pub body: String,
    pub own_body: String,
    pub previous_body: Option<String>,
    pub child_section_ids: Vec<String>,
    pub child_headings: Vec<String>,
    pub subsections: Vec<PlanSubsection>,
}

impl PlanDisplaySection {
    fn new(section: &PlanDiffSection) -> Self {
        Self {
            id: section.id.clone(),
            slug: section.slug.clone(),
            heading: section.heading.clone(),
            previous_heading: section.previous_heading.clone(),
            status: section.status,
            body: section.body.clone(),
            own_body: section.body.clone(),
            previous_body: section.previous_body.clone(),
            child_section_ids: Vec::new(),
            child_headings: Vec::new(),
            subsections: Vec::new(),
        }
    }

    fn fold_in(&mut self, child: &PlanDiffSection) {
        self.child_section_ids.push(child.id.clone());
        let previous_heading = non_empty(child.previous_heading.as_deref());
        for heading in [non_empty(Some(&child.heading)), previous_heading]
            .into_iter()
            .flatten()
        {
            if !self.child_headings.iter().any(|known| known == heading) {
                self.child_headings.push(heading.to_string());
            }
        }
        self.subsections.push(PlanSubsection {
            id: child.id.clone(),
            slug: child.slug.clone(),
            heading: child.heading.clone(),
            previous_heading: child.previous_heading.clone(),
            status: child.status,
            body: child.body.clone(),
            previous_body: child.previous_body.clone(),
        });

        if child.status != PlanSectionStatus::Removed {
            append_subsection(&mut self.body, &child.heading, &child.body);
        }
        let previous_body = child.previous_body.as_deref().unwrap_or_default();
        let existed_before =
            previous_heading.is_some() || !child.heading.is_empty() || !previous_body.is_empty();
        if child.status != PlanSectionStatus::Added && existed_before {
            append_subsection(
                self.previous_body.get_or_insert_default(),
                child.previous_heading.as_deref().unwrap_or(&child.heading),
                previous_body,
            );
        }
        if self.status != child.status {
            self.status = PlanSectionStatus::Updated;
        }
    }

    fn has_heading(&self, matches: impl Fn(&str) -> bool) -> bool {
        matches(&self.heading)
            || self.previous_heading.as_deref().is_some_and(&matches)
            || self.child_headings.iter().any(|child| matches(child))
    }
}

fn append_subsection(markdown: &mut String, heading: &str, body: &str) {
    let mut out = trim(markdown).to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str("### ");
    out.push_str(heading);
    let body = trim(body);
    if !body.is_empty() {
        out.push_str("\n\n");
        out.push_str(body);
    }
    *markdown = out;
}

pub fn group_plan_display_sections(sections: &[PlanDiffSection]) -> Vec<PlanDisplaySection> {
    let mut out: Vec<PlanDisplaySection> = Vec::new();
    let mut has_parent = false;
    for section in sections {
        let is_top_level = section.level <= 2;
        match out.last_mut().filter(|_| has_parent && !is_top_level) {
            Some(parent) => parent.fold_in(section),
            None => {
                out.push(PlanDisplaySection::new(section));
                has_parent = is_top_level;
            }
        }
    }
    out
}

pub fn find_display_section_by_id<'a>(
    sections: &'a [PlanDisplaySection],
    target_id: &str,
) -> Option<&'a PlanDisplaySection> {
    sections
        .iter()
        .find(|s| s.id == target_id || s.child_section_ids.iter().any(|id| id == target_id))
}

fn extract_nested_heading_section(
    body: &str,
    container_id: &str,
    display_section_id: &str,
    parent_heading: &str,
    matches: &impl Fn(&str) -> bool,
) -> Option<PlanContextSection> {
    let text = normalize_newlines(body);
    let lines: Vec<&str> = text.split('\n').collect();
    let mut fences = FenceTracker::default();
    let mut matched: Option<(usize, usize, &str)> = None;

    for (idx, line) in lines.iter().enumerate() {
        let outside = fences.step(trim(line)) == FenceLine::Outside;
        if let Some((level, title)) = parse_heading(line, 6).filter(|_| outside) {
            if level >= 4 && matches(title) {
                matched = Some((idx, level, title));
                break;
            }
        }
    }

    let (start_idx, start_level, title) = matched?;
    let mut end_idx = lines.len();
    let mut body_fences = FenceTracker::default();
    for (idx, line) in lines.iter().enumerate().skip(start_idx + 1) {
        let outside = body_fences.step(trim(line)) == FenceLine::Outside;
        if let Some((level, _)) = parse_heading(line, 6).filter(|_| outside) {
            if level <= start_level {
                end_idx = idx;
                break;
            }
        }
    }

    let extracted = trim(&lines[start_idx + 1..end_idx].join("\n")).to_string();
    Some(PlanContextSection {
        id: format!("{container_id}-{}", slugify_plan_heading(title, start_idx)),
        display_section_id: display_section_id.to_string(),
        heading: title.to_string(),
        parent_heading: non_empty(Some(trim(parent_heading))).map(str::to_string),
        body: extracted,
    })
}

fn subsection_context(section: &PlanDisplaySection, sub: &PlanSubsection) -> PlanContextSection {
    PlanContextSection {
        id: sub.id.clone(),
        display_section_id: section.id.clone(),
        heading: sub.heading.clone(),
        parent_heading: non_empty(Some(trim(&section.heading))).map(str::to_string),
        body: sub.body.clone(),
    }
}

fn section_context(section: &PlanDisplaySection) -> PlanContextSection {
    PlanContextSection {
        id: section.id.clone(),
        display_section_id: section.id.clone(),
        heading: section.heading.clone(),
        parent_heading: None,
        body: section.body.clone(),
    }
}

fn match_context_by_predicate(
    sections: &[PlanDisplaySection],
    pred: &impl Fn(&str) -> bool,
    include_previous: bool,
) -> Option<PlanContextSection> {
    let active_sections = || {
        sections
            .iter()
            .filter(|s| s.status != PlanSectionStatus::Removed)
    };
    for sec in active_sections() {
        for sub in sec
            .subsections
            .iter()
            .filter(|sub| sub.status != PlanSectionStatus::Removed)
        {
            if pred(&sub.heading)
                || (include_previous && sub.previous_heading.as_deref().is_some_and(pred))
            {
                return Some(subsection_context(sec, sub));
            }
        }
    }
    for sec in active_sections() {
        if pred(&sec.heading)
            || (include_previous && sec.previous_heading.as_deref().is_some_and(pred))
        {
            return Some(section_context(sec));
        }
    }
    if include_previous {
        return None;
    }
    for sec in active_sections() {
        for sub in sec
            .subsections
            .iter()
            .filter(|sub| sub.status != PlanSectionStatus::Removed)
        {
            if let Some(found) = extract_nested_heading_section(
                &sub.body,
                &sub.id,
                &sec.id,
                &sec.heading,
                pred,
            ) {
                return Some(found);
            }
        }
        if let Some(found) = extract_nested_heading_section(
            &sec.own_body,
            &sec.id,
            &sec.id,
            &sec.heading,
            pred,
        ) {
            return Some(found);
        }
    }
    None
}

fn split_breadcrumb(raw: &str) -> Option<(&str, &str)> {
    for sep in ["›", "→", "->", ">"] {
        if let Some((left, right)) = raw.rsplit_once(sep) {
            let left = trim(left);
            let right = trim(right);
            if !left.is_empty() && !right.is_empty() {
                return Some((left, right));
            }
        }
    }
    None
}

fn heading_matches(candidate: &str, target: &str, target_norm: &str) -> bool {
    candidate == target
        || (!target_norm.is_empty() && normalize_plan_heading(candidate) == target_norm)
}

fn resolve_breadcrumb(
    sections: &[PlanDisplaySection],
    parent_target: &str,
    leaf_target: &str,
) -> Option<PlanContextSection> {
    let parent_norm = normalize_plan_heading(parent_target);
    let leaf_norm = normalize_plan_heading(leaf_target);
    let leaf_pred = |h: &str| heading_matches(h, leaf_target, &leaf_norm);
    for sec in sections
        .iter()
        .filter(|s| s.status != PlanSectionStatus::Removed)
    {
        if !heading_matches(&sec.heading, parent_target, &parent_norm) {
            continue;
        }
        for sub in sec
            .subsections
            .iter()
            .filter(|sub| sub.status != PlanSectionStatus::Removed)
        {
            if leaf_pred(&sub.heading) {
                return Some(subsection_context(sec, sub));
            }
            if let Some(found) = extract_nested_heading_section(
                &sub.body,
                &sub.id,
                &sec.id,
                &sec.heading,
                &leaf_pred,
            ) {
                return Some(found);
            }
        }
        if let Some(found) = extract_nested_heading_section(
            &sec.own_body,
            &sec.id,
            &sec.id,
            &sec.heading,
            &leaf_pred,
        ) {
            return Some(found);
        }
    }
    match_context_by_predicate(sections, &leaf_pred, false)
}

pub fn resolve_plan_context_section(
    sections: &[PlanDisplaySection],
    heading: &str,
) -> Option<PlanContextSection> {
    let target = trim(heading);
    if target.is_empty() {
        return None;
    }
    if let Some(found) = match_context_by_predicate(sections, &|h| h == target, false) {
        return Some(found);
    }
    let normalized = normalize_plan_heading(target);
    if !normalized.is_empty() {
        if let Some(found) = match_context_by_predicate(
            sections,
            &|h| normalize_plan_heading(h) == normalized,
            false,
        ) {
            return Some(found);
        }
    }
    if let Some((parent, leaf)) = split_breadcrumb(target) {
        if let Some(found) = resolve_breadcrumb(sections, parent, leaf) {
            return Some(found);
        }
    }
    if normalized.len() >= 3 {
        if let Some(found) = match_context_by_predicate(
            sections,
            &|h| {
                let candidate = normalize_plan_heading(h);
                candidate.len() >= 3
                    && (candidate.contains(&normalized) || normalized.contains(&candidate))
            },
            false,
        ) {
            return Some(found);
        }
    }
    if let Some(found) = match_context_by_predicate(sections, &|h| h == target, true) {
        return Some(found);
    }
    if !normalized.is_empty() {
        return match_context_by_predicate(
            sections,
            &|h| normalize_plan_heading(h) == normalized,
            true,
        );
    }
    None
}

struct ScoredCandidate {
    context: PlanContextSection,
    heading_tokens: HashSet<String>,
    body_tokens: HashSet<String>,
    is_subsection: bool,
}

impl ScoredCandidate {
    fn from_section(context: PlanContextSection, body_for_tokens: &str, is_subsection: bool) -> Self {
        let heading_tokens = significant_tokens(&context.heading);
        let body_tokens = significant_tokens(&format!(
            "{} {}",
            context.heading,
            utf16_prefix(body_for_tokens, 1200)
        ));
        Self {
            context,
            heading_tokens,
            body_tokens,
            is_subsection,
        }
    }

    fn score(&self, query: &HashSet<String>) -> f64 {
        query
            .iter()
            .map(|token| {
                if self.heading_tokens.contains(token) {
                    2.0
                } else if self.body_tokens.contains(token) {
                    0.75
                } else {
                    0.0
                }
            })
            .sum()
    }
}

fn best_scored_candidate(
    candidates: Vec<ScoredCandidate>,
    query_text: &str,
    require_unique_winner: bool,
) -> Option<PlanContextSection> {
    let query = significant_tokens(query_text);
    if query.is_empty() {
        return None;
    }
    let mut best: Option<(f64, bool, usize)> = None;
    let mut second_score = 0.0_f64;
    for (idx, candidate) in candidates.iter().enumerate() {
        let score = candidate.score(&query);
        if score <= 0.0 {
            continue;
        }
        let beats_best = match best {
            None => true,
            Some((best_score, best_sub, _)) => {
                score > best_score || (score == best_score && candidate.is_subsection && !best_sub)
            }
        };
        if beats_best {
            if let Some((prev_best, _, _)) = best {
                second_score = second_score.max(prev_best);
            }
            best = Some((score, candidate.is_subsection, idx));
        } else {
            second_score = second_score.max(score);
        }
    }
    let (best_score, _, best_idx) = best?;
    if best_score < 2.0 {
        return None;
    }
    if require_unique_winner && best_score <= second_score {
        return None;
    }
    candidates.into_iter().nth(best_idx).map(|c| c.context)
}

fn all_scoring_candidates(sections: &[PlanDisplaySection]) -> Vec<ScoredCandidate> {
    let mut out = Vec::new();
    for sec in sections
        .iter()
        .filter(|s| s.status != PlanSectionStatus::Removed)
    {
        let active_subs: Vec<&PlanSubsection> = sec
            .subsections
            .iter()
            .filter(|sub| sub.status != PlanSectionStatus::Removed)
            .collect();
        for sub in &active_subs {
            out.push(ScoredCandidate::from_section(
                subsection_context(sec, sub),
                &sub.body,
                true,
            ));
        }
        let parent_body = if active_subs.is_empty() {
            sec.body.as_str()
        } else {
            sec.own_body.as_str()
        };
        out.push(ScoredCandidate::from_section(
            section_context(sec),
            parent_body,
            false,
        ));
    }
    out
}

pub fn resolve_question_context_section(
    sections: &[PlanDisplaySection],
    question: &OrchDecisionQuestion,
) -> Option<PlanContextSection> {
    let raw_heading = question
        .section_heading
        .as_deref()
        .map(trim)
        .filter(|h| !h.is_empty());

    if let Some(heading) = raw_heading {
        if let Some(found) = resolve_plan_context_section(sections, heading) {
            if found.parent_heading.is_none() {
                if let Some(parent) = sections.iter().find(|s| s.id == found.display_section_id) {
                    let sub_candidates: Vec<ScoredCandidate> = parent
                        .subsections
                        .iter()
                        .filter(|sub| sub.status != PlanSectionStatus::Removed)
                        .map(|sub| {
                            ScoredCandidate::from_section(
                                subsection_context(parent, sub),
                                &sub.body,
                                true,
                            )
                        })
                        .collect();
                    if sub_candidates.len() >= 2 {
                        if let Some(narrowed) =
                            best_scored_candidate(sub_candidates, &question.prompt, true)
                        {
                            return Some(narrowed);
                        }
                    }
                }
            }
            return Some(found);
        }
        if let Some(scored) =
            best_scored_candidate(all_scoring_candidates(sections), heading, false)
        {
            return Some(scored);
        }
    }

    best_scored_candidate(all_scoring_candidates(sections), &question.prompt, false)
}

pub fn find_display_section_by_heading<'a>(
    sections: &'a [PlanDisplaySection],
    heading: &str,
) -> Option<&'a PlanDisplaySection> {
    if is_blank(heading) {
        return None;
    }
    let exact = sections.iter().find(|s| s.has_heading(|h| h == heading));
    exact
        .or_else(|| {
            let normalized = normalize_plan_heading(heading);
            if normalized.is_empty() {
                return None;
            }
            sections
                .iter()
                .find(|s| s.has_heading(|h| normalize_plan_heading(h) == normalized))
        })
        .or_else(|| {
            let resolved = resolve_plan_context_section(sections, heading)?;
            sections.iter().find(|s| s.id == resolved.display_section_id)
        })
}

pub fn pick_default_plan_section_id(
    sections: &[PlanDisplaySection],
    has_previous_version: bool,
) -> Option<&str> {
    sections
        .iter()
        .find(|s| has_previous_version && s.status != PlanSectionStatus::Unchanged)
        .or(sections.first())
        .map(|s| s.id.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanPager<'a> {
    pub index: usize,
    pub total: usize,
    pub current: &'a PlanDisplaySection,
    pub previous: Option<&'a PlanDisplaySection>,
    pub next: Option<&'a PlanDisplaySection>,
}

pub fn plan_pager<'a>(
    sections: &'a [PlanDisplaySection],
    active_id: Option<&str>,
    has_previous_version: bool,
) -> Option<PlanPager<'a>> {
    let position = |id: &str| sections.iter().position(|s| s.id == id);
    let index = active_id.and_then(position).or_else(|| {
        pick_default_plan_section_id(sections, has_previous_version).and_then(position)
    })?;
    Some(PlanPager {
        index,
        total: sections.len(),
        current: &sections[index],
        previous: index.checked_sub(1).map(|at| &sections[at]),
        next: sections.get(index + 1),
    })
}
