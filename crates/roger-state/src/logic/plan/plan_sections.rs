use super::plan_card::normalize_plan_heading;
use super::plan_diff::{PlanDiffSection, PlanSectionStatus};
use super::text::{is_blank, non_empty, trim};

/// A top-level section with its `###` subsections folded into its text.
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
    /// Current and previous headings of the folded subsections.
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

/// The section with this id, or the one a subsection with this id is folded into.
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

/// The first changed section of a revised plan, else the first section.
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

/// Where the reader is among the sections; an unknown `active_id` means the default section.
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

#[cfg(test)]
mod tests {
    use super::super::plan_diff::diff_plan_documents;
    use super::*;
    use PlanSectionStatus::{Added, Removed, Unchanged, Updated};

    fn section(id: &str, level: usize, heading: &str, body: &str) -> PlanDiffSection {
        PlanDiffSection {
            id: id.to_string(),
            slug: id.to_string(),
            level,
            heading: heading.to_string(),
            previous_heading: Some(heading.to_string()),
            status: Unchanged,
            blocks: vec![],
            body: body.to_string(),
            previous_body: Some(String::new()),
            additions: 0,
            deletions: 0,
        }
    }

    fn versioned(
        id: &str,
        level: usize,
        heading: &str,
        status: PlanSectionStatus,
        body: &str,
        previous_body: Option<&str>,
    ) -> PlanDiffSection {
        PlanDiffSection {
            status,
            previous_heading: previous_body.map(|_| heading.to_string()),
            previous_body: previous_body.map(str::to_string),
            ..section(id, level, heading, body)
        }
    }

    fn headings(sections: &[PlanDisplaySection]) -> Vec<&str> {
        sections.iter().map(|s| s.heading.as_str()).collect()
    }

    #[test]
    fn folds_subsections_under_their_parent() {
        let doc = |view: &str| {
            format!("## Architecture\nTop-level summary.\n\n### State Layer\nKeep state in store.\n\n### View Layer\n{view}\n\n## Rollout\nShip in one step.")
        };
        let diff = diff_plan_documents(
            Some(&doc("Render with Svelte.")),
            &doc("Render with Svelte 5 runes."),
            None,
        );
        let grouped = group_plan_display_sections(&diff.sections);
        assert_eq!(headings(&grouped), ["Architecture", "Rollout"]);
        let parent = &grouped[0];
        assert_eq!(parent.child_section_ids.len(), 2);
        assert_eq!(parent.child_headings, ["State Layer", "View Layer"]);
        assert_eq!(
            parent.body,
            "Top-level summary.\n\n### State Layer\n\nKeep state in store.\n\n### View Layer\n\nRender with Svelte 5 runes."
        );
        assert!(parent
            .previous_body
            .as_deref()
            .unwrap()
            .contains("### View Layer\n\nRender with Svelte."));
        assert_eq!(parent.status, Updated);
        assert_eq!(grouped[1].status, Unchanged);
    }

    #[test]
    fn a_changed_subsection_updates_its_parent() {
        for (parent, child, body, previous_body) in [
            (
                versioned("s1", 2, "Parent", Unchanged, "Intro.", Some("Intro.")),
                versioned("s2", 3, "New Child", Added, "Added body.", None),
                "Intro.\n\n### New Child\n\nAdded body.",
                "Intro.",
            ),
            (
                versioned("s1", 2, "Parent", Unchanged, "Intro.", Some("Intro.")),
                versioned("s2", 3, "Old Child", Removed, "", Some("Gone body.")),
                "Intro.",
                "Intro.\n\n### Old Child\n\nGone body.",
            ),
            (
                versioned("s1", 2, "Renamed Parent", Removed, "", Some("Old intro.")),
                versioned(
                    "s2",
                    3,
                    "Kept Child",
                    Unchanged,
                    "Kept body.",
                    Some("Kept body."),
                ),
                "### Kept Child\n\nKept body.",
                "Old intro.\n\n### Kept Child\n\nKept body.",
            ),
            (
                versioned("p", 2, "Design", Added, "New intro.", None),
                versioned("c", 3, "Login", Unchanged, "Same text.", Some("Same text.")),
                "New intro.\n\n### Login\n\nSame text.",
                "### Login\n\nSame text.",
            ),
        ] {
            let grouped = group_plan_display_sections(&[parent, child]);
            assert_eq!(grouped[0].status, Updated);
            assert_eq!(grouped[0].body, body);
            assert_eq!(grouped[0].previous_body.as_deref(), Some(previous_body));
        }
    }

    #[test]
    fn only_subsections_below_a_parent_are_folded() {
        let leading = group_plan_display_sections(&[
            section("l1", 3, "Preamble", "Before any H2."),
            section("l2", 3, "Notes", "Also before H2."),
            section("p1", 2, "Main", ""),
            section("c1", 3, "Details", "Child body."),
        ]);
        assert_eq!(headings(&leading), ["Preamble", "Notes", "Main"]);
        assert_eq!(leading[2].child_section_ids, ["c1"]);
        assert_eq!(leading[2].body, "### Details\n\nChild body.");

        for level in [1, 3] {
            let flat = group_plan_display_sections(&[
                section("a", level, "Alpha", "A"),
                section("b", level, "Beta", "B"),
            ]);
            assert_eq!(headings(&flat), ["Alpha", "Beta"]);
            assert!(flat[0].child_section_ids.is_empty());
        }
        assert!(group_plan_display_sections(&[]).is_empty());
    }

    #[test]
    fn keeps_a_renamed_subsections_previous_heading() {
        let mut child = versioned("c1", 3, "Endpoints v2", Updated, "GET /v2", Some("GET /v1"));
        child.previous_heading = Some("Endpoints".to_string());
        let grouped = group_plan_display_sections(&[section("p1", 2, "API", ""), child]);
        assert_eq!(grouped[0].child_headings, ["Endpoints v2", "Endpoints"]);
        assert_eq!(grouped[0].body, "### Endpoints v2\n\nGET /v2");
        assert_eq!(
            grouped[0].previous_body.as_deref(),
            Some("### Endpoints\n\nGET /v1")
        );
    }

    #[test]
    fn finds_sections_by_id_and_heading() {
        let renamed = |id: &str, level, heading: &str, previous: &str| PlanDiffSection {
            previous_heading: Some(previous.to_string()),
            ..section(id, level, heading, "")
        };
        let grouped = group_plan_display_sections(&[
            renamed("p1", 2, "1. Architecture Overview", "Old Overview"),
            renamed("c1", 3, "2. State Store", "Store Design"),
            section("p2", 2, "Testing Strategy", ""),
        ]);
        let by_id = |id: &str| find_display_section_by_id(&grouped, id).map(|s| s.id.as_str());
        assert_eq!(by_id("p1"), Some("p1"));
        assert_eq!(by_id("c1"), Some("p1"));
        assert_eq!(by_id("missing"), None);

        for (heading, id) in [
            ("1. Architecture Overview", Some("p1")),
            ("Old Overview", Some("p1")),
            ("2. State Store", Some("p1")),
            ("Store Design", Some("p1")),
            ("architecture overview", Some("p1")),
            ("state store", Some("p1")),
            ("testing strategy", Some("p2")),
            ("nonexistent", None),
            ("", None),
        ] {
            let found = find_display_section_by_heading(&grouped, heading);
            assert_eq!(found.map(|s| s.id.as_str()), id);
        }
    }

    #[test]
    fn opens_on_the_first_change_of_a_revision() {
        assert_eq!(pick_default_plan_section_id(&[], false), None);
        assert_eq!(pick_default_plan_section_id(&[], true), None);

        let status = |id: &str, status| versioned(id, 2, id, status, "", Some(""));
        let sections = group_plan_display_sections(&[
            status("s1", Unchanged),
            status("s2", Updated),
            status("s3", Added),
        ]);
        assert_eq!(pick_default_plan_section_id(&sections, false), Some("s1"));
        assert_eq!(pick_default_plan_section_id(&sections, true), Some("s2"));

        let unchanged =
            group_plan_display_sections(&[status("u1", Unchanged), status("u2", Unchanged)]);
        assert_eq!(pick_default_plan_section_id(&unchanged, true), Some("u1"));
    }

    #[test]
    fn pages_through_the_sections() {
        let diff = diff_plan_documents(
            None,
            "## Alpha\nAlpha body.\n\n## Beta\nBeta body.\n\n## Gamma\nGamma body.",
            None,
        );
        let sections = group_plan_display_sections(&diff.sections);
        let at = |active: Option<&str>| {
            let pager = plan_pager(&sections, active, false).unwrap();
            let heading = |s: Option<&'_ PlanDisplaySection>| s.map(|s| s.heading.clone());
            (
                pager.index,
                heading(pager.previous),
                pager.current.heading.clone(),
                heading(pager.next),
            )
        };
        let some = |text: &str| Some(text.to_string());
        let (alpha, beta, gamma) = ("Alpha".into(), "Beta".into(), "Gamma".into());
        assert_eq!(at(None), (0, None, alpha, some("Beta")));
        assert_eq!(
            at(Some(&sections[1].id)),
            (1, some("Alpha"), beta, some("Gamma"))
        );
        assert_eq!(at(Some(&sections[2].id)), (2, some("Beta"), gamma, None));
        assert_eq!(at(Some("gone")).0, 0);
        assert_eq!(plan_pager(&sections[..1], None, false).unwrap().next, None);
        assert_eq!(plan_pager(&[], None, false), None);
    }
}
