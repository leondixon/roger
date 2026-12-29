use super::widgets::{column, fill, row, wrapping_row, View};
use super::Section;
use roger_core::{
    Edges, FontKind, FontWeight, IconKind, RichText, SettingsAction, TextAlign, TextSpan,
    TextStyle,
};
use roger_kit::{divider, label, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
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
                    "No workspace",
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
    let tokens = view.tokens;
    let mut blocks = Vec::new();
    let show_saved = view.show("saved-approvals");
    let show_session = view.show("session-approvals");
    if show_saved {
        let entry = super::search::entry("saved-approvals");
        let mut block = column(10.0)
            .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
            .child(
                column(2.0)
                    .child(view.title(entry.label))
                    .child(view.detail(entry.description)),
            );
        let projects = by_project(view);
        if projects.is_empty() {
            let copy_style = TextStyle {
                font: FontKind::Sans,
                size: 12.5,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.text_secondary,
                align: TextAlign::Center,
                wrap: true,
            };
            let mut bold = TextSpan::new("Always allow", &copy_style);
            bold.weight = FontWeight::Bold;
            let copy = Element::rich_text(RichText::new(
                &copy_style,
                vec![
                    TextSpan::new("Choose ", &copy_style),
                    bold,
                    TextSpan::new(
                        " on a permission prompt and Roger will stop asking for that exact action in that workspace.",
                        &copy_style,
                    ),
                ],
            ))
            .with_style(LayoutStyle::default().max_w(362.0));
            block = block.child(
                view.empty_with_icon(
                    "approvals-empty",
                    Some(IconKind::ShieldCheck),
                    "No saved approvals yet",
                    None,
                )
                .child(copy),
            );
        } else {
            block = block.child(
                column(12.0)
                    .with_style(LayoutStyle::column().w_full().gap(12.0).shrink(0.0))
                    .children(projects.iter().map(|project| group(view, project))),
            );
        }
        blocks.push(block);
    }
    if show_session {
        if show_saved {
            blocks.push(divider(tokens));
        }
        let entry = super::search::entry("session-approvals");
        let mut block = column(10.0)
            .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
            .child(
                column(2.0)
                    .child(view.title(entry.label))
                    .child(view.detail(entry.description)),
            );
        let mut rules: Vec<&ApprovalRule> = view.state.session_approval_rules().iter().collect();
        rules.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        if rules.is_empty() {
            block = block.child(view.muted(
                "Nothing allowed for this session. Rules you add with Allow for this session appear here until Roger restarts.",
            ));
        } else {
            let mut list = column(0.0)
                .with_style(LayoutStyle::column().w_full().shrink(0.0).clip())
                .with_background(tokens.bg_surface)
                .with_radius(10.0);
            for (i, rule) in rules.into_iter().enumerate() {
                if i > 0 {
                    list = list.child(divider(tokens));
                }
                let project = if rule.project_name.is_empty() {
                    "No workspace"
                } else {
                    &rule.project_name
                };
                list = list.child(rule_row(view, rule, &format!("{project} · since")));
            }
            block = block.child(list);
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
    let left = row(8.0)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(8.0)
                .align(Align::Center),
        )
        .child(
            label(
                project.name,
                13.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            )
            .ellipsis(),
        )
        .child(
            label(
                format!("{count} {noun}"),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );
    let header = row(8.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(8.0, 10.0, 8.0, 14.0))
                .gap(8.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(left)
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
    let mut card = column(0.0)
        .with_test_id(format!("approval-project-{}", project.id))
        .with_label(project.name)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).clip())
        .with_background(tokens.bg_surface)
        .with_radius(10.0)
        .child(header)
        .child(divider(tokens));
    for (i, rule) in project.rules.iter().enumerate() {
        if i > 0 {
            card = card.child(divider(tokens));
        }
        card = card.child(rule_row(view, rule, "Saved"));
    }
    card
}

fn rule_row(view: &View<'_>, rule: &ApprovalRule, since: &str) -> Element {
    let tokens = view.tokens;
    let kind = match rule.tool_key.split_once(':') {
        Some((kind, _)) if !kind.is_empty() => kind,
        _ => &rule.tool_key,
    };
    let date = format_date(&rule.created_at, view.state.utc_offset_minutes);
    let revoke = view
        .card_button(
            &format!("approval-revoke-{}", rule.id),
            "Revoke",
            ButtonVariant::Secondary,
            None,
            SettingsAction::RevokeApproval(rule.id.clone()),
        )
        .with_label(format!("Revoke “{}”", rule.label));
    row(12.0)
        .with_test_id(format!("approval-{}", rule.id))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(9.0, 10.0, 9.0, 14.0))
                .gap(12.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(
            fill(3.0)
                .child(
                    label(
                        &rule.label,
                        12.5,
                        FontWeight::Regular,
                        tokens.text_primary,
                    )
                    .ellipsis(),
                )
                .child(
                    wrapping_row(6.0)
                        .child(view.pill_badge(kind, Tone::Neutral, true))
                        .child(
                            roger_kit::mono_line(&rule.tool_key, 11.0, tokens.text_secondary)
                                .with_tooltip(rule.tool_key.clone())
                                .ellipsis(),
                        )
                        .child(label("·", 11.0, FontWeight::Regular, tokens.text_muted))
                        .child(
                            label(
                                format!("{since} {date}"),
                                11.0,
                                FontWeight::Regular,
                                tokens.text_muted,
                            )
                            .ellipsis(),
                        ),
                ),
        )
        .child(revoke)
}
