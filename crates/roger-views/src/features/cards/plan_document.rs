use super::plan_replies::markdown;
use crate::main_view::RenderCtx;
use roger_core::{Border, CardsAction, FontWeight, IconKind, Role, UiAction};
use roger_kit::rich::highlight_text;
use roger_kit::{button, chip_toggle, label, paragraph, spacer, ButtonVariant};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchPlanChangeSummary, PlanChangeKind};
use roger_state::features::cards::plan_document::PlanDocumentView;
use roger_state::logic::plan::plan_diff::PlanSectionStatus;
use roger_state::logic::plan::plan_sections::PlanDisplaySection;

fn chip(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    active: bool,
    action: CardsAction,
) -> Element {
    iconed_chip(ctx, test_id, text, active, None, action.into())
}

fn iconed_chip(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    active: bool,
    icon: Option<IconKind>,
    action: UiAction,
) -> Element {
    chip_toggle(
        test_id,
        text,
        active,
        icon,
        action,
        ctx.is_hovered(test_id),
        ctx.tokens,
    )
    .with_selected(active)
}

fn row() -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .gap(8.0)
            .align(Align::Center)
            .shrink(0.0),
    )
}

fn column() -> Element {
    Element::column(Role::Region).with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
}

fn revision_bar(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    view: &PlanDocumentView,
    previous: usize,
) -> Element {
    let tokens = ctx.tokens;
    let reading = ctx.state.plan_reading(decision_id);
    let summarising = reading.summary_open;
    let mut bar = row()
        .with_label("Plan revision comparison")
        .child(label(
            format!("v{previous} → v{}", view.version),
            11.5,
            FontWeight::SemiBold,
            tokens.text_secondary,
        ))
        .child(spacer());
    if view.changed() > 0 {
        bar = bar.child(chip(
            ctx,
            "plan-ai-summary",
            "AI Summary",
            summarising,
            CardsAction::TogglePlanSummary(decision_id.to_string()),
        ));
    }
    let compare = if reading.comparing && !summarising {
        "Hide comparison".to_string()
    } else {
        format!("Compare with v{previous}")
    };
    bar.child(chip(
        ctx,
        "plan-show-changes",
        "Show changes",
        !summarising && ctx.state.plan_shows_changes_only(decision_id, view),
        CardsAction::TogglePlanChanges(decision_id.to_string()),
    ))
    .child(chip(
        ctx,
        "plan-compare",
        &compare,
        reading.comparing && !summarising,
        CardsAction::TogglePlanCompare(decision_id.to_string()),
    ))
}

fn section_tabs(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    view: &PlanDocumentView,
    sections: &[&PlanDisplaySection],
    open: Option<&str>,
) -> Element {
    let all = ctx.state.plan_reading(decision_id).all_sections;
    let mut tabs = Element::row(Role::TabList)
        .with_label("Plan sections")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .arrow_navigation(true);
    let revised = view.previous_version.is_some();
    for (index, section) in sections.iter().enumerate() {
        let changed = revised && section.status != PlanSectionStatus::Unchanged;
        let name = section_name(section);
        let mut text = if changed {
            format!("• {name}")
        } else {
            name.to_string()
        };
        let asked = view.decisions_in(&section.id);
        match asked {
            [] => {}
            [(at, _)] => text.push_str(&format!(" · D{}", at + 1)),
            several => text.push_str(&format!(" · {}D", several.len())),
        }
        let replying = view.has_open_reply(&section.id);
        let mut tab = iconed_chip(
            ctx,
            &format!("plan-section-{index}"),
            &text,
            !all && open == Some(section.id.as_str()),
            replying.then_some(IconKind::MessageSquare),
            select(decision_id, section),
        );
        let mut notes: Vec<String> = asked
            .iter()
            .map(|(at, prompt)| format!("Decision {}: {prompt}", at + 1))
            .collect();
        if replying {
            notes.push("Has open reply".to_string());
        }
        if !notes.is_empty() {
            let notes = notes.join(" · ");
            tab = tab
                .with_label(format!("{text}, {notes}"))
                .with_tooltip(notes);
        }
        tabs = tabs.child(tab);
    }
    tabs.child(spacer()).child(chip(
        ctx,
        "plan-all-sections",
        "All sections",
        all,
        CardsAction::TogglePlanSections(decision_id.to_string()),
    ))
}

fn select(decision_id: &str, section: &PlanDisplaySection) -> UiAction {
    CardsAction::SelectPlanSection {
        decision_id: decision_id.to_string(),
        section_id: section.id.clone(),
    }
    .into()
}

fn decisions(ctx: &RenderCtx<'_>, view: &PlanDocumentView, section_id: &str) -> Vec<Element> {
    view.decisions_in(section_id)
        .iter()
        .map(|(at, prompt)| {
            let text = format!("Decision {}: {prompt}", at + 1);
            row().child(iconed_chip(
                ctx,
                &format!("plan-decision-{at}"),
                &text,
                false,
                Some(IconKind::ArrowUpRight),
                UiAction::SetPlanStep(at + 1),
            ))
        })
        .collect()
}

fn pager(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    sections: &[&PlanDisplaySection],
    at: usize,
) -> Element {
    let step = |test_id: &str, fallback: &str, lead: &str, to: Option<&&PlanDisplaySection>| {
        let text = to.map_or_else(
            || fallback.to_string(),
            |section| format!("{lead}{}", section_name(section)),
        );
        let action = select(decision_id, to.copied().unwrap_or(sections[at]));
        let button = button(
            test_id,
            &text,
            ButtonVariant::Ghost,
            None,
            action,
            ctx.is_hovered(test_id),
            ctx.is_focused(test_id),
            ctx.tokens,
        );
        if to.is_some() {
            button
        } else {
            button.with_disabled(true).with_effects(0.5, 0.0, 0.0)
        }
    };
    let before = at.checked_sub(1).and_then(|at| sections.get(at));
    row()
        .with_label("Plan section navigation")
        .child(step("plan-section-previous", "Previous", "← ", before))
        .child(spacer())
        .child(label(
            format!("{} / {}", at + 1, sections.len()),
            11.5,
            FontWeight::Medium,
            ctx.tokens.text_muted,
        ))
        .child(spacer())
        .child(step(
            "plan-section-next",
            "Next",
            "Next: ",
            sections.get(at + 1),
        ))
}

fn section_name(section: &PlanDisplaySection) -> &str {
    if section.heading.is_empty() {
        "Overview"
    } else {
        &section.heading
    }
}

fn point(ctx: &RenderCtx<'_>, kind: &str, text: &str) -> Element {
    row()
        .child(label(
            kind,
            11.0,
            FontWeight::SemiBold,
            ctx.tokens.text_muted,
        ))
        .child(paragraph(text, 12.5, ctx.tokens.text_primary, 1.45))
}

fn ready_summary(ctx: &RenderCtx<'_>, summary: &OrchPlanChangeSummary) -> Element {
    let tokens = ctx.tokens;
    let mut body = column().child(paragraph(
        summary.headline.as_str(),
        14.0,
        tokens.text_strong,
        1.4,
    ));
    for change in &summary.points {
        let kind = match change.kind {
            PlanChangeKind::Added => "Added",
            PlanChangeKind::Changed | PlanChangeKind::Unknown => "Changed",
            PlanChangeKind::Removed => "Removed",
        };
        body = body.child(point(ctx, kind, &change.text));
    }
    if !summary.omitted_sections.is_empty() {
        body = body.child(paragraph(
            format!(
                "Not covered, too long to include: {}",
                summary.omitted_sections.join(" · ")
            ),
            12.0,
            tokens.text_muted,
            1.45,
        ));
    }
    body
}

fn summary(ctx: &RenderCtx<'_>, view: &PlanDocumentView, previous: usize) -> Element {
    let ready = ctx
        .state
        .features
        .artifacts
        .change_summaries
        .get(&view.artifact_id);
    let body = if let Some(summary) = ready {
        ready_summary(ctx, summary)
    } else if let Some(error) = ctx
        .state
        .plan_summary_command()
        .and_then(|command| ctx.state.load_error(command))
    {
        failed_summary(ctx, view, error)
    } else {
        column().child(paragraph(
            format!("Summarising what changed since v{previous}…"),
            12.5,
            ctx.tokens.text_muted,
            1.45,
        ))
    };
    body.with_label("AI summary of changes")
}

fn failed_summary(ctx: &RenderCtx<'_>, view: &PlanDocumentView, error: &str) -> Element {
    let tokens = ctx.tokens;
    let why = if ctx.state.features.cards.no_summary_model {
        "No AI model is set up for summaries.".to_string()
    } else {
        format!("Couldn't write the summary: {error}.")
    };
    let mut body = column().child(paragraph(
        format!("{why} These sections changed:"),
        12.5,
        tokens.text_muted,
        1.45,
    ));
    for section in &view.sections {
        let kind = match section.status {
            PlanSectionStatus::Unchanged => continue,
            PlanSectionStatus::Added => "Added",
            PlanSectionStatus::Updated => "Changed",
            PlanSectionStatus::Removed => "Removed",
        };
        body = body.child(point(ctx, kind, section_name(section)));
    }
    match ctx.state.plan_summary_command() {
        Some(retry) => body.child(button(
            "plan-summary-retry",
            "Retry",
            ButtonVariant::Secondary,
            None,
            UiAction::run(retry),
            ctx.is_hovered("plan-summary-retry"),
            ctx.is_focused("plan-summary-retry"),
            tokens,
        )),
        None => body,
    }
}

fn section_text(
    ctx: &RenderCtx<'_>,
    task_id: &str,
    key: String,
    text: Option<&str>,
    empty: String,
) -> Element {
    match text.filter(|text| !text.trim().is_empty()) {
        Some(text) => markdown(ctx, key, task_id, text),
        None => paragraph(empty, 12.0, ctx.tokens.text_muted, 1.45),
    }
}

fn heading(ctx: &RenderCtx<'_>, section: &PlanDisplaySection) -> Element {
    label(
        section_name(section),
        14.0,
        FontWeight::SemiBold,
        ctx.tokens.text_strong,
    )
    .with_role(Role::Heading)
}

fn compared(
    ctx: &RenderCtx<'_>,
    task_id: &str,
    view: &PlanDocumentView,
    previous: usize,
    section: &PlanDisplaySection,
) -> Element {
    let cell = |title: String, text: Element| {
        Element::column(Role::Region)
            .with_label(title.clone())
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .w(0.0)
                    .p(10.0)
                    .gap(6.0),
            )
            .with_border(Border::new(1.0, ctx.tokens.border_subtle))
            .with_radius(8.0)
            .child(label(
                title,
                10.5,
                FontWeight::SemiBold,
                ctx.tokens.text_muted,
            ))
            .child(text)
    };
    let before = section.previous_body.as_deref();
    let before = before.filter(|_| section.status != PlanSectionStatus::Added);
    let after = (section.status != PlanSectionStatus::Removed).then_some(section.body.as_str());
    column().child(heading(ctx, section)).child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(8.0).shrink(0.0))
            .child(cell(
                format!("v{previous} · Previous"),
                section_text(
                    ctx,
                    task_id,
                    format!("plan-before:{}:{}", view.artifact_id, section.id),
                    before,
                    format!("Not in v{previous}"),
                ),
            ))
            .child(cell(
                format!("v{} · Current", view.version),
                section_text(
                    ctx,
                    task_id,
                    format!("plan-after:{}:{}", view.artifact_id, section.id),
                    after,
                    format!("Removed in v{}", view.version),
                ),
            )),
    )
}

pub(crate) fn plan_sections(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    task_id: &str,
) -> Option<Element> {
    let view = ctx.state.features.cards.plan_view.as_ref()?;
    let reading = ctx.state.plan_reading(decision_id);
    let sections = ctx.state.plan_visible_sections(decision_id, view);
    let open = ctx.state.plan_open_section(decision_id, view);
    let previous = view.previous_version;
    let mut body = column();
    if let Some(previous) = previous {
        body = body.child(revision_bar(ctx, decision_id, view, previous));
        if reading.summary_open && view.changed() > 0 {
            return Some(body.child(summary(ctx, view, previous)));
        }
        if sections.is_empty() {
            return Some(body.child(paragraph(
                format!("No changes since v{previous}."),
                12.5,
                ctx.tokens.text_muted,
                1.45,
            )));
        }
    }
    if sections.len() > 1 {
        body = body.child(section_tabs(
            ctx,
            decision_id,
            view,
            &sections,
            open.as_deref(),
        ));
    }
    let position = sections
        .iter()
        .position(|section| Some(section.id.as_str()) == open.as_deref());
    let shown = match position {
        Some(at) if sections.len() > 1 && !reading.all_sections => &sections[at..=at],
        _ => &sections[..],
    };
    for section in shown {
        body = body.child(match previous.filter(|_| reading.comparing) {
            Some(previous) => compared(ctx, task_id, view, previous, section),
            None => {
                let text = markdown(
                    ctx,
                    format!("plan-section:{}:{}", view.artifact_id, section.id),
                    task_id,
                    &section.body,
                );
                if section.heading.is_empty() {
                    column().child(text)
                } else {
                    column().child(heading(ctx, section)).child(text)
                }
            }
        });
        body = body.children(decisions(ctx, view, &section.id));
    }
    if let Some(at) = position.filter(|_| sections.len() > 1 && !reading.all_sections) {
        body = body.child(pager(ctx, decision_id, &sections, at));
    }
    let quotes = ctx.state.plan_highlight_quotes(decision_id);
    highlight_text(&mut body, &quotes, ctx.tokens.warning.with_alpha(0.24));
    Some(body)
}
