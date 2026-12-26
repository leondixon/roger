use super::widgets::{column, fill, row, View};
use super::Section;
use roger_core::{FontWeight, SettingsAction};
use roger_kit::{label, ButtonVariant, Tone};
use roger_layout::Element;
use roger_state::approvals::ApprovalRule;
use roger_state::logic::threads::age::format_date;

struct Project<'a> {
    id: &'a str,
    name: &'a str,
    rules: Vec<&'a ApprovalRule>,
}

fn by_project<'a>(view: &View<'a>) -> Vec<Project<'a>> {
    let state = view.state;
    let mut projects: Vec<Project<'a>> = Vec::new();
    for rule in state.saved_approval_rules() {
        match projects.iter_mut().find(|p| p.id == rule.project_id) {
            Some(project) => project.rules.push(rule),
            None => {
                let live = state.projects.iter().find(|p| p.id == rule.project_id);
                let name = [
                    live.map_or("", |p| p.name.as_str()),
                    &rule.project_name,
                    &rule.project_id,
                    "No project",
                ]
                .into_iter()
                .find(|name| !name.is_empty())
                .unwrap_or_default();
                projects.push(Project {
                    id: &rule.project_id,
                    name,
                    rules: vec![rule],
                });
            }
        }
    }
    for project in &mut projects {
        project
            .rules
            .sort_by(|a, b| b.created_at.cmp(&a.created_at));
    }
    projects.sort_by_key(|project| project.name.to_lowercase());
    projects
}

pub(super) fn build(view: &View<'_>) -> Section {
    let mut blocks = Vec::new();
    if view.show("saved-approvals") {
        let entry = super::search::entry("saved-approvals");
        let mut block = column(8.0)
            .child(view.title(entry.label))
            .child(view.detail(entry.description));
        let projects = by_project(view);
        if projects.is_empty() {
            block = block.child(view.empty(
                "approvals-empty",
                "No saved approvals yet",
                Some(
                    "Choose Always allow on a permission prompt and Roger will stop asking for that exact action in that project.",
                ),
            ));
        } else {
            block = block.children(projects.iter().map(|project| group(view, project)));
        }
        blocks.push(block);
    }
    if view.show("session-approvals") {
        let entry = super::search::entry("session-approvals");
        let mut block = column(8.0)
            .child(view.title(entry.label))
            .child(view.detail(entry.description));
        let mut rules: Vec<&ApprovalRule> = view.state.session_approval_rules().iter().collect();
        rules.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        if rules.is_empty() {
            block = block.child(view.muted(
                "Nothing allowed for this session. Rules you add with Allow for this session appear here until Roger restarts.",
            ));
        } else {
            block = block.children(rules.into_iter().map(|rule| {
                let project = if rule.project_name.is_empty() {
                    "No project"
                } else {
                    &rule.project_name
                };
                rule_row(view, rule, &format!("{project} · since"))
            }));
        }
        blocks.push(block);
    }
    Section {
        actions: Vec::new(),
        blocks,
    }
}

fn group(view: &View<'_>, project: &Project<'_>) -> Element {
    let tokens = view.tokens;
    let count = project.rules.len();
    let noun = if count == 1 { "rule" } else { "rules" };
    let header = row(8.0)
        .child(label(
            project.name,
            12.5,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(view.muted(&format!("{count} {noun}")))
        .child(fill(0.0))
        .child(
            view.button(
                &format!("approval-revoke-all-{}", project.id),
                "Revoke all",
                ButtonVariant::Ghost,
                None,
                SettingsAction::RevokeProjectApprovals(project.id.to_string()),
            )
            .with_label(format!(
                "Revoke all saved approvals for {}",
                project.name
            )),
        );
    column(6.0)
        .with_test_id(format!("approval-project-{}", project.id))
        .with_label(project.name)
        .child(header)
        .children(
            project
                .rules
                .iter()
                .map(|rule| rule_row(view, rule, "Saved")),
        )
}

fn rule_row(view: &View<'_>, rule: &ApprovalRule, since: &str) -> Element {
    let kind = match rule.tool_key.split_once(':') {
        Some((kind, _)) if !kind.is_empty() => kind,
        _ => &rule.tool_key,
    };
    let date = format_date(&rule.created_at, view.state.utc_offset_minutes);
    let revoke = view
        .button(
            &format!("approval-revoke-{}", rule.id),
            "Revoke",
            ButtonVariant::Secondary,
            None,
            SettingsAction::RevokeApproval(rule.id.clone()),
        )
        .with_label(format!("Revoke “{}”", rule.label));
    view.card(&format!("approval-{}", rule.id)).child(
        row(12.0)
            .child(
                fill(4.0)
                    .child(view.title(&rule.label))
                    .child(row(6.0).child(view.badge(kind, Tone::Neutral)))
                    .child(view.mono(&rule.tool_key))
                    .child(view.muted(&format!("{since} {date}"))),
            )
            .child(revoke),
    )
}
