use super::plan_card::normalize_plan_heading;
use super::plan_diff::{PlanDiffSection, PlanSectionStatus};
use super::text::{is_blank, non_empty, trim};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanDisplaySection {
    pub id: String,
    pub slug: String,
    pub heading: String,
    pub previous_heading: Option<String>,
    pub status: PlanSectionStatus,
    pub body: String,
    pub previous_body: Option<String>,
    pub child_section_ids: Vec<String>,
    pub child_headings: Vec<String>,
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
            previous_body: section.previous_body.clone(),
            child_section_ids: Vec::new(),
            child_headings: Vec::new(),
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

pub fn find_display_section_by_heading<'a>(
    sections: &'a [PlanDisplaySection],
    heading: &str,
) -> Option<&'a PlanDisplaySection> {
    if is_blank(heading) {
        return None;
    }
    let exact = sections.iter().find(|s| s.has_heading(|h| h == heading));
    exact.or_else(|| {
        let normalized = normalize_plan_heading(heading);
        if normalized.is_empty() {
            return None;
        }
        sections
            .iter()
            .find(|s| s.has_heading(|h| normalize_plan_heading(h) == normalized))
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
