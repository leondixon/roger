use super::plan_card::{normalize_plan_heading, slugify_plan_heading};
use super::plan_diff::{PlanDiffSection, PlanSectionStatus};
use super::plan_sections::{group_plan_display_sections, PlanDisplaySection};
use super::text::{heading, is_blank, normalize_newlines, trim, FenceLine, FenceTracker};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanOutline {
    pub contracts: Vec<PlanDisplaySection>,
    pub risks: Vec<PlanDisplaySection>,
    pub overview: Vec<PlanDisplaySection>,
    pub details: Vec<PlanDisplaySection>,
}

impl PlanOutline {
    pub fn pinned_by_heading(&self, target: &str) -> Option<&PlanDisplaySection> {
        let target = normalize_plan_heading(target);
        self.contracts
            .iter()
            .chain(&self.risks)
            .find(|section| !target.is_empty() && normalize_plan_heading(&section.heading) == target)
    }

    pub fn is_single_section(&self) -> bool {
        self.contracts.is_empty() && self.risks.is_empty() && self.details.len() == 1
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pinned {
    Contract,
    Risk,
}

fn pinned_kind(raw: &str) -> Option<Pinned> {
    let normalized = normalize_plan_heading(raw);
    let has = |words: &[&str]| normalized.split(' ').any(|word| words.contains(&word));
    if has(&["risk", "risks"]) {
        return Some(Pinned::Risk);
    }
    if has(&["test", "tests", "testing", "check", "checks"]) {
        return None;
    }
    let contract = has(&["contract", "contracts", "schema", "schemas"])
        || normalized.contains("data model");
    contract.then_some(Pinned::Contract)
}

const BOLD_LINE_LEVEL: usize = 7;

fn nested_heading(line: &str) -> Option<(usize, &str)> {
    heading(line, 6).or_else(|| {
        let bold = trim(line).strip_prefix("**")?;
        let title = bold
            .strip_suffix("**")
            .or_else(|| bold.strip_suffix("**:"))?;
        (!title.contains("**")).then_some((BOLD_LINE_LEVEL, title.trim_end_matches(':')))
    })
}

fn split_contracts(body: &str) -> (String, Vec<(String, String)>) {
    let text = normalize_newlines(body);
    let mut fences = FenceTracker::default();
    let mut kept: Vec<&str> = Vec::new();
    let mut found: Vec<(usize, &str, Vec<&str>)> = Vec::new();
    let mut inside = false;
    for line in text.split('\n') {
        let outside_fence = fences.step(trim(line)) == FenceLine::Outside;
        if let Some((level, title)) = nested_heading(line).filter(|_| outside_fence) {
            let nested = inside && found.last().is_some_and(|(open, _, _)| level > *open);
            if !nested {
                inside = pinned_kind(title) == Some(Pinned::Contract);
                if inside {
                    found.push((level, title, Vec::new()));
                    continue;
                }
            }
        }
        match found.last_mut().filter(|_| inside) {
            Some((_, _, lines)) => lines.push(line),
            None => kept.push(line),
        }
    }
    let found = found
        .into_iter()
        .map(|(_, title, lines)| (title.to_string(), trim(&lines.join("\n")).to_string()))
        .collect();
    (trim(&kept.join("\n")).to_string(), found)
}

fn lift_nested_contracts(section: &PlanDiffSection) -> (PlanDiffSection, Vec<PlanDisplaySection>) {
    let (body, now) = split_contracts(&section.body);
    let (previous_body, before) = match section.previous_body.as_deref().map(split_contracts) {
        Some((body, found)) => (Some(body), found),
        None => (None, Vec::new()),
    };
    if now.is_empty() && before.is_empty() {
        return (section.clone(), Vec::new());
    }
    let gone = before
        .iter()
        .filter(|(title, _)| !now.iter().any(|(known, _)| known == title))
        .map(|(title, _)| (title, None));
    let lifted = now
        .iter()
        .map(|(title, text)| (title, Some(text)))
        .chain(gone)
        .enumerate()
        .map(|(index, (title, text))| {
            let old = before.iter().find(|(known, _)| known == title);
            let old = old.map(|(_, text)| text.clone());
            let status = match (section.status, text, &old) {
                (PlanSectionStatus::Updated, None, _) => PlanSectionStatus::Removed,
                (PlanSectionStatus::Updated, Some(_), None) => PlanSectionStatus::Added,
                (PlanSectionStatus::Updated, Some(text), Some(old)) if text == old => {
                    PlanSectionStatus::Unchanged
                }
                (status, _, _) => status,
            };
            let slug = slugify_plan_heading(title, index);
            PlanDisplaySection {
                id: format!("{}-{index}-{slug}", section.id),
                slug,
                heading: title.clone(),
                previous_heading: None,
                status,
                body: text.cloned().unwrap_or_default(),
                own_body: text.cloned().unwrap_or_default(),
                previous_body: old,
                child_section_ids: Vec::new(),
                child_headings: Vec::new(),
                subsections: Vec::new(),
            }
        })
        .collect();
    let unchanged = section.status == PlanSectionStatus::Updated
        && previous_body.as_deref() == Some(body.as_str());
    let rest = PlanDiffSection {
        body,
        previous_body,
        status: if unchanged {
            PlanSectionStatus::Unchanged
        } else {
            section.status
        },
        ..section.clone()
    };
    (rest, lifted)
}

pub fn outline_plan_sections(sections: &[PlanDiffSection]) -> PlanOutline {
    let mut outline = PlanOutline::default();
    let mut rest = Vec::new();
    let mut at = 0;
    while let Some(section) = sections.get(at) {
        let Some(kind) = pinned_kind(&section.heading) else {
            let (kept, lifted) = lift_nested_contracts(section);
            rest.push(kept);
            outline.contracts.extend(lifted);
            at += 1;
            continue;
        };
        let children = if section.level <= 2 {
            sections[at + 1..]
                .iter()
                .take_while(|next| next.level > 2)
                .count()
        } else {
            0
        };
        let end = at + 1 + children;
        let pinned = match kind {
            Pinned::Contract => &mut outline.contracts,
            Pinned::Risk => &mut outline.risks,
        };
        pinned.extend(group_plan_display_sections(&sections[at..end]));
        at = end;
    }
    let (overview, details) = group_plan_display_sections(&rest)
        .into_iter()
        .filter(|section| {
            !is_blank(&section.body) || section.previous_body.as_deref().is_some_and(|b| !is_blank(b))
        })
        .partition(|section| normalize_plan_heading(&section.heading) == "overview");
    outline.overview = overview;
    outline.details = details;
    if outline.contracts.is_empty() && outline.risks.is_empty() && outline.details.is_empty() {
        outline.details = std::mem::take(&mut outline.overview);
    }
    outline
}
