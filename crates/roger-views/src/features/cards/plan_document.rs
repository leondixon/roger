use super::plan_replies::markdown;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, CardsAction, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    Role, ScrollAxis, Selectable, TextAlign, TextStyle, UiAction,
};
use roger_kit::rich::highlight_text;
use roger_kit::{
    button, chip_toggle, divider, label, paragraph, scroll_area, scroll_axis, scroll_scope,
    spacer, ButtonVariant,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchPlanChangeSummary, PlanChangeKind};
use roger_state::features::cards::plan_document::PlanDocumentView;
use roger_state::logic::plan::plan_diff::PlanSectionStatus;
use roger_state::logic::plan::plan_sections::PlanDisplaySection;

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
        bar = bar.child(iconed_chip(
            ctx,
            "plan-ai-summary",
            "AI Summary",
            summarising,
            Some(IconKind::Sparkle),
            CardsAction::TogglePlanSummary(decision_id.to_string()).into(),
        ));
    }
    let compare = if reading.comparing && !summarising {
        "Hide comparison".to_string()
    } else {
        format!("Compare with v{previous}")
    };
    bar.child(iconed_chip(
        ctx,
        "plan-show-changes",
        "Show changes",
        !summarising && ctx.state.plan_shows_changes_only(decision_id, view),
        Some(IconKind::Filter),
        CardsAction::TogglePlanChanges(decision_id.to_string()).into(),
    ))
    .child(iconed_chip(
        ctx,
        "plan-compare",
        &compare,
        reading.comparing && !summarising,
        Some(IconKind::Columns2),
        CardsAction::TogglePlanCompare(decision_id.to_string()).into(),
    ))
}

fn section_tabs(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    view: &PlanDocumentView,
    sections: &[&PlanDisplaySection],
    open: Option<&str>,
    side_chat_section: Option<&str>,
) -> Element {
    let tokens = ctx.tokens;
    let all = ctx.state.plan_reading(decision_id).all_sections;
    let scroller = scroll_scope(
        scroll_area(ctx.ui, "plan-section-tabs", tokens),
        ctx.ui,
        decision_id,
    );
    let mut list = scroll_axis(scroller, ScrollAxis::Horizontal)
        .with_role(Role::TabList)
        .with_label("Plan sections")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(2.0)
                .align(Align::Center)
                .clip(),
        )
        .arrow_navigation(true);
    if let Some(scroll) = list.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }
    let revised = view.previous_version.is_some();
    for (index, section) in sections.iter().enumerate() {
        let changed = revised && section.status != PlanSectionStatus::Unchanged;
        let name = section_name(section);
        let asked = view.decisions_in(&section.id);
        let badge_text = match asked {
            [] => None,
            [(at, _)] => Some(format!("D{}", at + 1)),
            several => Some(format!("{}D", several.len())),
        };
        let replying = view.has_open_reply(&section.id)
            || side_chat_section == Some(section.id.as_str());
        let active = !all && open == Some(section.id.as_str());
        let test_id = format!("plan-section-{index}");
        let hovered = ctx.is_hovered(&test_id);
        let fg = if active {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let weight = if active {
            FontWeight::SemiBold
        } else {
            FontWeight::Medium
        };
        let mut label_row = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0));
        if changed {
            label_row = label_row.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                    .with_background(tokens.accent_text)
                    .with_radius(2.5),
            );
        }
        label_row = label_row.child(Element::text(
            name,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight,
                line_height: 1.45,
                color: fg,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
        if let Some(tag) = badge_text.as_deref() {
            label_row = label_row.child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .px(4.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(if active {
                        tokens.accent_soft
                    } else {
                        tokens.bg_surface_hover
                    })
                    .with_radius(6.0)
                    .child(Element::text(
                        tag,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 10.0,
                            weight: FontWeight::Medium,
                            line_height: 1.5,
                            color: if active {
                                tokens.accent_text
                            } else {
                                tokens.text_secondary
                            },
                            align: TextAlign::Center,
                            wrap: false,
                        },
                    )),
            );
        }
        if replying {
            label_row = label_row.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                    .with_background(tokens.warning)
                    .with_radius(2.5),
            );
        }
        let underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(if active {
                tokens.accent_color
            } else {
                Color::TRANSPARENT
            });
        let mut accessible = if changed {
            format!("• {name}")
        } else {
            name.to_string()
        };
        if let Some(tag) = badge_text.as_deref() {
            accessible.push_str(&format!(" · {tag}"));
        }
        let mut notes: Vec<String> = asked
            .iter()
            .map(|(at, prompt)| format!("Decision {}: {prompt}", at + 1))
            .collect();
        if replying {
            notes.push("Has open reply".to_string());
        }
        let mut tab = Element::column(Role::Tab)
            .with_test_id(&test_id)
            .with_label(if notes.is_empty() {
                accessible
            } else {
                format!("{accessible}, {}", notes.join(" · "))
            })
            .with_selected(active)
            .with_action(select(decision_id, section))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(9.0, 10.0, 0.0, 10.0))
                    .gap(7.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label_row)
            .child(underline);
        if hovered && !active {
            tab = tab.with_background(tokens.bg_surface_hover);
        }
        if !notes.is_empty() {
            tab = tab.with_tooltip(notes.join(" · "));
        }
        list = list.child(tab);
    }

    let all_hovered = ctx.is_hovered("plan-all-sections");
    let mut all_btn = Element::row(Role::Button)
        .with_test_id("plan-all-sections")
        .with_label("All sections")
        .with_selected(all)
        .with_action(CardsAction::TogglePlanSections(decision_id.to_string()).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(6.0)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(
            "All sections",
            11.0,
            FontWeight::Medium,
            if all || all_hovered {
                tokens.text_strong
            } else {
                tokens.text_muted
            },
        ));
    if all {
        all_btn = all_btn.with_background(tokens.bg_surface_active);
    } else if all_hovered {
        all_btn = all_btn.with_background(tokens.bg_surface_hover);
    }

    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(list)
                .child(all_btn),
        )
        .child(divider(tokens))
}

fn select(decision_id: &str, section: &PlanDisplaySection) -> UiAction {
    CardsAction::SelectPlanSection {
        decision_id: decision_id.to_string(),
        section_id: section.id.clone(),
    }
    .into()
}

fn decision_links(ctx: &RenderCtx<'_>, view: &PlanDocumentView, section_id: &str) -> Vec<Element> {
    let tokens = ctx.tokens;
    view.decisions_in(section_id)
        .iter()
        .map(|(at, prompt)| {
            let test_id = format!("plan-decision-{at}");
            let text = format!("Decision {}", at + 1);
            let hovered = ctx.is_hovered(&test_id);
            let focused = ctx.is_focused(&test_id);
            let fg = if hovered || focused {
                tokens.accent_text
            } else {
                tokens.text_muted
            };
            Element::row(Role::Button)
                .with_test_id(&test_id)
                .with_label(text.clone())
                .with_tooltip(prompt.clone())
                .with_action(UiAction::SetPlanStep(at + 1))
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(6.0, 2.0))
                        .gap(3.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_radius(6.0)
                .child(label(text, 11.0, FontWeight::Medium, fg))
                .child(Element::icon(IconKind::ArrowRight, fg, 11.0))
        })
        .collect()
}

fn pager(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    sections: &[&PlanDisplaySection],
    at: usize,
) -> Element {
    let step = |test_id: &str,
                fallback: &str,
                lead: &str,
                icon_left: Option<IconKind>,
                icon_right: Option<IconKind>,
                to: Option<&&PlanDisplaySection>| {
        let text = to.map_or_else(
            || fallback.to_string(),
            |section| format!("{lead}{}", section_name(section)),
        );
        let action = select(decision_id, to.copied().unwrap_or(sections[at]));
        let enabled = to.is_some();
        let hovered = enabled && ctx.is_hovered(test_id);
        let focused = enabled && ctx.is_focused(test_id);
        let tokens = ctx.tokens;
        let fg = if hovered {
            tokens.text_strong
        } else {
            tokens.text_secondary
        };
        let mut button = Element::row(Role::Button)
            .with_test_id(test_id)
            .with_label(text.clone())
            .with_action(action)
            .with_disabled(!enabled)
            .with_focusable(enabled)
            .with_focused(focused)
            .with_cursor(if enabled {
                CursorKind::Pointer
            } else {
                CursorKind::Default
            })
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(8.0, 4.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(1.0)
                    .clip(),
            );
        if hovered {
            button = button.with_background(tokens.bg_surface_hover);
        }
        if let Some(icon) = icon_left {
            button = button.child(Element::icon(icon, fg, 13.0));
        }
        button = button.child(
            Element::text(
                text,
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.45,
                    color: fg,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        );
        if let Some(icon) = icon_right {
            button = button.child(Element::icon(icon, fg, 13.0));
        }
        if enabled {
            button
        } else {
            button.with_effects(0.4, 0.0, 0.0)
        }
    };
    let before = at.checked_sub(1).and_then(|at| sections.get(at));
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(divider(ctx.tokens))
        .child(
            Element::row(Role::Region)
                .with_label("Plan section navigation")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::new(12.0, 0.0, 4.0, 0.0))
                        .gap(12.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(step(
                    "plan-section-previous",
                    "Previous",
                    "",
                    Some(IconKind::ArrowLeft),
                    None,
                    before,
                ))
                .child(spacer())
                .child(Element::text(
                    format!("{} / {}", at + 1, sections.len()),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.3,
                        color: ctx.tokens.text_muted,
                        align: TextAlign::Center,
                        wrap: false,
                    },
                ))
                .child(spacer())
                .child(step(
                    "plan-section-next",
                    "Next",
                    "Next: ",
                    None,
                    Some(IconKind::ArrowRight),
                    sections.get(at + 1),
                )),
        )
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

fn heading(ctx: &RenderCtx<'_>, artifact_id: &str, section: &PlanDisplaySection) -> Element {
    label(
        section_name(section),
        14.0,
        FontWeight::SemiBold,
        ctx.tokens.text_strong,
    )
    .with_letter_spacing_em(-0.012)
    .with_selectable(Selectable {
        key: format!("plan-heading:{artifact_id}:{}", section.id),
        brk: BlockBreak::Paragraph,
        ..Selectable::default()
    })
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
    column()
        .child(heading(ctx, &view.artifact_id, section))
        .child(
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
    let side_chat_section = ctx.state.plan_side_chat_section_id(decision_id, view);
    let previous = view.previous_version;
    let mut body = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0));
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
            side_chat_section.as_deref(),
        ));
    }
    let position = sections
        .iter()
        .position(|section| Some(section.id.as_str()) == open.as_deref());
    let shown = match position {
        Some(at) if sections.len() > 1 && !reading.all_sections => &sections[at..=at],
        _ => &sections[..],
    };
    let tokens = ctx.tokens;
    for (idx, section) in shown.iter().enumerate() {
        let side_highlighted = side_chat_section.as_deref() == Some(section.id.as_str());
        if idx > 0 && !side_highlighted {
            body = body.child(divider(tokens));
        }
        let content = match previous.filter(|_| reading.comparing) {
            Some(previous) => compared(ctx, task_id, view, previous, section),
            None => {
                let text = markdown(
                    ctx,
                    format!("plan-section:{}:{}", view.artifact_id, section.id),
                    task_id,
                    &section.body,
                );
                let links = decision_links(ctx, view, &section.id);
                let has_links = !links.is_empty();
                let mut sec_head = Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .align(Align::Center)
                            .gap(8.0)
                            .shrink(0.0),
                    )
                    .child(heading(ctx, &view.artifact_id, section));
                if has_links {
                    sec_head = sec_head.child(spacer()).child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .align(Align::Center)
                                    .gap(8.0)
                                    .shrink(0.0),
                            )
                            .children(links),
                    );
                }
                let mut sec_col = if side_highlighted {
                    Element::column(Role::Region)
                        .with_style(
                            LayoutStyle::column()
                                .margin(Edges::xy(-22.0, 0.0))
                                .padding(Edges::xy(22.0, 16.0))
                                .gap(9.0)
                                .shrink(0.0),
                        )
                        .with_background(tokens.accent_soft.with_alpha(tokens.accent_soft.a * 0.32))
                } else {
                    Element::column(Role::Region).with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::xy(0.0, 16.0))
                            .gap(9.0)
                            .shrink(0.0),
                    )
                };
                if !section.heading.is_empty() || has_links {
                    sec_col = sec_col.child(sec_head);
                }
                sec_col.child(text)
            }
        };
        body = body.child(content);
    }
    if let Some(at) = position.filter(|_| sections.len() > 1 && !reading.all_sections) {
        body = body.child(pager(ctx, decision_id, &sections, at));
    }
    let quotes = ctx.state.plan_highlight_quotes(decision_id);
    highlight_text(&mut body, &quotes, ctx.tokens.warning.with_alpha(0.24));
    Some(body)
}
