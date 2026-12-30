use super::plan_replies::{markdown, runnable_markdown};
use super::plan_side_chats::settled_edits_pill;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, CardsAction, Color, CursorKind, DocumentsAction, Edges, FontKind,
    FontWeight, IconKind, InlinePlanViewMode, ResolvedTokens, RichText, Role, ScrollAxis,
    Selectable, SpanChip, TextAlign, TextSpan, TextStyle, UiAction,
};
use roger_kit::rich::{highlight_text, MarkdownView};
use roger_kit::{
    button, chip_toggle, divider, label, mono_line, paragraph, scroll_area, scroll_axis,
    scroll_scope, spacer, split_wrapping_row, wrapping_row, ButtonVariant,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchPlanChangeSummary, PlanChangeKind};
use roger_state::features::cards::plan_document::PlanDocumentView;
use roger_state::logic::plan::plan_diff::{
    diff_markdown_table, word_similarity, DiffTableRowKind, PlanDiffBlock, PlanDiffSection,
    PlanSectionStatus, TableDiff, WordChange,
};
use roger_state::logic::plan::plan_sections::PlanDisplaySection;
use roger_text::md::{strip_for_plain_text, Block as MdBlock};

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
    let mut toggles = wrapping_row(6.0);
    if view.changed() > 0 {
        toggles = toggles.child(iconed_chip(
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
    toggles = toggles
        .child(iconed_chip(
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
        ));
    let mut bar = split_wrapping_row(8.0)
        .with_label("Plan revision comparison")
        .child(
            label(
                format!("v{previous} → v{}", view.version),
                11.5,
                FontWeight::SemiBold,
                tokens.text_secondary,
            )
            .ellipsis(),
        )
        .child(toggles);
    bar.style.flex_shrink = 0.0;
    bar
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
        let inline_touched = !view.chat_ids_for_section(&section.id).is_empty();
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
        if inline_touched {
            label_row = label_row.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                    .with_background(tokens.success)
                    .with_radius(2.5),
            );
        } else if replying {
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
    older: Option<Element>,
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
        .with_background(ctx.tokens.bg_surface)
        .child(divider(ctx.tokens))
        .child(
            Element::row(Role::Region)
                .with_label("Plan section navigation")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(6.0, 4.0))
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
                .children(older)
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
    current: bool,
) -> Element {
    match text.filter(|text| !text.trim().is_empty()) {
        Some(text) if current => runnable_markdown(ctx, key, task_id, text),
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
    .ellipsis()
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
                    false,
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
                    true,
                ),
            )),
    )
}

fn inline_view_segmented(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    mode: InlinePlanViewMode,
) -> Element {
    let tokens = ctx.tokens;
    let seg = |test_id: &str, text: &str, target: InlinePlanViewMode| {
        let active = mode == target;
        let hovered = ctx.is_hovered(test_id);
        let bg = if active {
            tokens.bg_surface_active
        } else if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        };
        let fg = if active {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        Element::row(Role::Button)
            .with_test_id(test_id)
            .with_label(text)
            .with_selected(active)
            .with_action(
                CardsAction::SetInlinePlanView {
                    decision_id: decision_id.to_string(),
                    mode: target,
                }
                .into(),
            )
            .with_focusable(true)
            .with_focused(ctx.is_focused(test_id))
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(8.0, 2.0))
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(bg)
            .with_radius(999.0)
            .child(label(
                text,
                11.0,
                if active {
                    FontWeight::SemiBold
                } else {
                    FontWeight::Medium
                },
                fg,
            ))
    };
    Element::row(Role::Region)
        .with_test_id("plan-inline-view-toggle")
        .with_label("Inline diff view mode")
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(2.0, 2.0))
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(seg("plan-inline-view-diff", "Diff", InlinePlanViewMode::Diff))
        .child(seg(
            "plan-inline-view-clean",
            "Clean",
            InlinePlanViewMode::Clean,
        ))
        .child(seg("plan-inline-view-base", "Base", InlinePlanViewMode::Base))
}

fn diff_bar_wrap(
    bar_color: Color,
    bg_color: Color,
    content: Element,
    click_action: Option<UiAction>,
) -> Element {
    let mut outer = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).clip())
        .with_background(bg_color)
        .with_radius(6.0)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(2.5).shrink(0.0))
                .with_background(bar_color),
        )
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .padding(Edges::xy(10.0, 6.0))
                        .gap(6.0),
                )
                .child(content),
        );
    if let Some(action) = click_action {
        outer = outer.with_action(action).with_cursor(CursorKind::Pointer);
    }
    outer
}

fn render_code_diff(ctx: &RenderCtx<'_>, old_text: &str, new_text: &str) -> Element {
    let tokens = ctx.tokens;
    let mut card = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(10.0, 8.0))
                .gap(2.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0);
    for line in old_text.lines() {
        card = card.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(6.0, 1.0))
                        .gap(6.0)
                        .shrink(0.0),
                )
                .with_background(tokens.danger.with_alpha(0.10))
                .with_radius(3.0)
                .child(mono_line("-", 11.5, tokens.danger))
                .child(
                    Element::text(
                        line,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.5,
                            weight: FontWeight::Regular,
                            line_height: 1.4,
                            color: tokens.text_secondary,
                            align: TextAlign::Left,
                            wrap: true,
                        },
                    )
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                ),
        );
    }
    for line in new_text.lines() {
        card = card.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(6.0, 1.0))
                        .gap(6.0)
                        .shrink(0.0),
                )
                .with_background(tokens.success.with_alpha(0.10))
                .with_radius(3.0)
                .child(mono_line("+", 11.5, tokens.success))
                .child(
                    Element::text(
                        line,
                        TextStyle {
                            font: FontKind::Mono,
                            size: 11.5,
                            weight: FontWeight::Regular,
                            line_height: 1.4,
                            color: tokens.text_primary,
                            align: TextAlign::Left,
                            wrap: true,
                        },
                    )
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                ),
        );
    }
    card
}

fn render_table_diff(
    ctx: &RenderCtx<'_>,
    task_id: &str,
    key: &str,
    table: &TableDiff,
) -> Element {
    let tokens = ctx.tokens;
    let cell_style = TextStyle {
        font: FontKind::Sans,
        size: 12.0,
        weight: FontWeight::Regular,
        line_height: 1.4,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: true,
    };
    let header_style = TextStyle {
        font: FontKind::Sans,
        size: 11.5,
        weight: FontWeight::SemiBold,
        line_height: 1.35,
        color: tokens.text_secondary,
        align: TextAlign::Left,
        wrap: true,
    };
    let doc_key = format!("plan-inline-tbl:{key}");
    let doc_view = ctx.state.features.documents.view(&doc_key);
    let event_doc = doc_key.clone();
    let event_task = task_id.to_string();
    let events = move |event| {
        Some(
            DocumentsAction::Event {
                document: event_doc.clone(),
                task_id: Some(event_task.clone()),
                chat_id: None,
                event,
            }
            .into(),
        )
    };
    let marks = crate::features::status_chips::status_marks(ctx);
    let mut md_view = MarkdownView::new(&doc_key);
    md_view.events = Some(&events);
    md_view.state = Some(&doc_view);
    md_view.statuses = Some(&marks);

    let mut header_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(10.0, 6.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface_hover);
    for h in &table.headers {
        let spans = md_view.inline_spans(h.as_str(), &header_style, tokens);
        header_row = header_row.child(
            Element::rich_text(RichText::new(&header_style, spans))
                .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0).w(0.0)),
        );
    }

    let mut container = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0).clip())
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(6.0)
        .child(header_row);

    for diff_row in &table.rows {
        container = container.child(divider(tokens));
        let (bar_color, row_bg) = match diff_row.kind {
            DiffTableRowKind::Added => (Some(tokens.success), tokens.success.with_alpha(0.08)),
            DiffTableRowKind::Removed => (Some(tokens.danger), tokens.danger.with_alpha(0.07)),
            DiffTableRowKind::Modified | DiffTableRowKind::Unchanged => (None, Color::TRANSPARENT),
        };
        let mut cells_row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .padding(Edges::xy(10.0, 6.0))
                    .gap(8.0),
            );
        for cell in &diff_row.cells {
            let cell_el = match diff_row.kind {
                DiffTableRowKind::Removed => {
                    let old_val = cell.old_text.as_deref().unwrap_or("");
                    let spans = md_view
                        .inline_spans(old_val, &cell_style, tokens)
                        .into_iter()
                        .map(|mut span| {
                            span.color = tokens.text_muted;
                            span.strike = true;
                            span.action = None;
                            span.cmd_action = None;
                            span.href = None;
                            span.hover = None;
                            span
                        })
                        .collect();
                    Element::rich_text(RichText::new(&cell_style, spans))
                }
                DiffTableRowKind::Modified if cell.changed => {
                    let mut spans = Vec::new();
                    if let Some(old_val) = cell.old_text.as_deref().filter(|s| !s.is_empty()) {
                        for span in md_view.inline_spans(old_val, &cell_style, tokens) {
                            spans.push(style_diff_span(span, WordChange::Removed, tokens));
                        }
                        if !cell.new_text.is_empty() {
                            spans.push(TextSpan::new(" ", &cell_style));
                        }
                    }
                    if !cell.new_text.is_empty() {
                        for span in md_view.inline_spans(cell.new_text.as_str(), &cell_style, tokens)
                        {
                            spans.push(style_diff_span(span, WordChange::Added, tokens));
                        }
                    }
                    Element::rich_text(RichText::new(&cell_style, spans))
                }
                _ => {
                    let spans = md_view.inline_spans(cell.new_text.as_str(), &cell_style, tokens);
                    Element::rich_text(RichText::new(&cell_style, spans))
                }
            };
            cells_row = cells_row.child(
                cell_el.with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0).w(0.0)),
            );
        }
        let mut outer = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().shrink(0.0))
            .with_background(row_bg);
        if let Some(color) = bar_color {
            outer = outer.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(2.5).shrink(0.0))
                    .with_background(color),
            );
        }
        outer = outer.child(cells_row);
        container = container.child(outer);
    }

    container
}

struct DiffSpanToken {
    span: TextSpan,
    atomic: bool,
}

fn tokenize_styled_spans(spans: Vec<TextSpan>) -> Vec<DiffSpanToken> {
    let mut tokens = Vec::new();
    for span in spans {
        if span.text.is_empty() {
            continue;
        }
        if span.chip.is_some() || span.pill.is_some() {
            tokens.push(DiffSpanToken { span, atomic: true });
            continue;
        }
        let mut rest = span.text.as_str();
        while let Some(first) = rest.chars().next() {
            let len = if first == '\n' {
                1
            } else {
                let space = first.is_whitespace();
                rest.find(|c: char| c == '\n' || c.is_whitespace() != space)
                    .unwrap_or(rest.len())
            };
            let mut piece = span.clone();
            piece.text = rest[..len].to_string();
            tokens.push(DiffSpanToken {
                span: piece,
                atomic: false,
            });
            rest = &rest[len..];
        }
    }
    tokens
}

const MAX_INLINE_DIFF_CELLS: usize = 160_000;

enum InlineDiffOp {
    Eq(usize),
    Del(usize),
    Add(usize),
}

fn diff_styled_tokens(old: &[DiffSpanToken], new: &[DiffSpanToken]) -> Vec<InlineDiffOp> {
    let (m, n) = (old.len(), new.len());
    if m * n > MAX_INLINE_DIFF_CELLS {
        let mut ops = Vec::with_capacity(m + n);
        for i in 0..m {
            ops.push(InlineDiffOp::Del(i));
        }
        for j in 0..n {
            ops.push(InlineDiffOp::Add(j));
        }
        return ops;
    }
    let width = n + 1;
    let mut dp = vec![0u32; (m + 1) * width];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * width + j] = if old[i].span.text == new[j].span.text {
                dp[(i + 1) * width + (j + 1)] + 1
            } else {
                dp[(i + 1) * width + j].max(dp[i * width + (j + 1)])
            };
        }
    }
    let mut ops = Vec::with_capacity(m + n);
    let (mut i, mut j) = (0, 0);
    while i < m && j < n {
        if old[i].span.text == new[j].span.text {
            ops.push(InlineDiffOp::Eq(j));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * width + j] >= dp[i * width + (j + 1)] {
            ops.push(InlineDiffOp::Del(i));
            i += 1;
        } else {
            ops.push(InlineDiffOp::Add(j));
            j += 1;
        }
    }
    while i < m {
        ops.push(InlineDiffOp::Del(i));
        i += 1;
    }
    while j < n {
        ops.push(InlineDiffOp::Add(j));
        j += 1;
    }
    ops
}

fn style_diff_span(mut span: TextSpan, change: WordChange, tokens: &ResolvedTokens) -> TextSpan {
    match change {
        WordChange::Same => span,
        WordChange::Removed => {
            span.color = tokens.danger;
            span.strike = true;
            span.action = None;
            span.cmd_action = None;
            span.href = None;
            span.hover = None;
            span.chip = Some(match span.chip {
                Some(existing) => SpanChip {
                    fill: tokens.danger.with_alpha(0.14),
                    border: Some(Border::new(1.0, tokens.danger.with_alpha(0.25))),
                    ..existing
                },
                None => SpanChip {
                    fill: tokens.danger.with_alpha(0.12),
                    border: None,
                    radius: 3.0,
                    pad_x: 2.0,
                },
            });
            span
        }
        WordChange::Added => {
            span.chip = Some(match span.chip {
                Some(existing) => SpanChip {
                    fill: tokens.success.with_alpha(0.16),
                    border: Some(Border::new(1.0, tokens.success.with_alpha(0.28))),
                    ..existing
                },
                None => SpanChip {
                    fill: tokens.success.with_alpha(0.14),
                    border: None,
                    radius: 3.0,
                    pad_x: 2.0,
                },
            });
            span
        }
    }
}

fn can_merge_spans(a: &TextSpan, b: &TextSpan) -> bool {
    a.font == b.font
        && a.size == b.size
        && a.weight == b.weight
        && a.color == b.color
        && a.italic == b.italic
        && a.underline == b.underline
        && a.strike == b.strike
        && a.chip == b.chip
        && a.pill.is_none()
        && b.pill.is_none()
        && a.action == b.action
        && a.cmd_action == b.cmd_action
        && a.href == b.href
        && a.hover == b.hover
}

fn render_word_diff(
    ctx: &RenderCtx<'_>,
    task_id: &str,
    key: &str,
    old_text: &str,
    new_text: &str,
) -> Element {
    let tokens = ctx.tokens;
    let style = TextStyle {
        font: FontKind::Sans,
        size: 13.0,
        weight: FontWeight::Regular,
        line_height: 1.5,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: true,
    };
    let doc_key = format!("plan-inline-wd:{key}");
    let doc_view = ctx.state.features.documents.view(&doc_key);
    let event_doc = doc_key.clone();
    let event_task = task_id.to_string();
    let events = move |event| {
        Some(
            DocumentsAction::Event {
                document: event_doc.clone(),
                task_id: Some(event_task.clone()),
                chat_id: None,
                event,
            }
            .into(),
        )
    };
    let marks = crate::features::status_chips::status_marks(ctx);
    let mut md_view = MarkdownView::new(&doc_key);
    md_view.size = style.size;
    md_view.line_height = style.line_height;
    md_view.events = Some(&events);
    md_view.state = Some(&doc_view);
    md_view.statuses = Some(&marks);

    let old_tokens = tokenize_styled_spans(md_view.inline_spans(old_text, &style, tokens));
    let new_tokens = tokenize_styled_spans(md_view.inline_spans(new_text, &style, tokens));
    let ops = diff_styled_tokens(&old_tokens, &new_tokens);

    let mut spans: Vec<TextSpan> = Vec::new();
    let mut last_atomic = false;
    for op in ops {
        let (token, change) = match op {
            InlineDiffOp::Eq(j) => (&new_tokens[j], WordChange::Same),
            InlineDiffOp::Del(i) => (&old_tokens[i], WordChange::Removed),
            InlineDiffOp::Add(j) => (&new_tokens[j], WordChange::Added),
        };
        let styled = style_diff_span(token.span.clone(), change, tokens);
        if !token.atomic && !last_atomic {
            if let Some(prev) = spans
                .last_mut()
                .filter(|prev| can_merge_spans(prev, &styled))
            {
                prev.text.push_str(&styled.text);
                continue;
            }
        }
        last_atomic = token.atomic;
        spans.push(styled);
    }

    let rich = Element::rich_text(RichText::new(&style, spans));
    let new_blocks = md_view.parse_blocks(new_text);
    if let [MdBlock::List {
        ordered,
        start,
        items,
    }] = new_blocks.as_slice()
    {
        if items.len() == 1 {
            let line = style.size * style.line_height;
            let sign = if *ordered {
                Element::text(
                    format!("{start}."),
                    TextStyle {
                        align: TextAlign::Right,
                        wrap: false,
                        ..style.clone()
                    },
                )
                .with_style(LayoutStyle::default().min_w(14.0).shrink(0.0))
            } else {
                Element::container(Role::Region)
                    .with_style(
                        LayoutStyle::default()
                            .w(5.0)
                            .h(5.0)
                            .margin(Edges::new(((line - 5.0) * 0.5).round(), 3.0, 0.0, 6.0))
                            .shrink(0.0),
                    )
                    .with_background(style.color)
                    .with_radius(2.5)
            };
            return Element::row(Role::ListItem)
                .with_style(LayoutStyle::row().w_full().gap(6.0).shrink(0.0))
                .child(sign)
                .child(
                    rich.with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
                );
        }
    }
    rich
}

pub(super) fn render_inline_diff_blocks(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    task_id: &str,
    artifact_id: &str,
    section_id: &str,
    inline_diff: &PlanDiffSection,
    primary_chat_id: Option<&str>,
) -> Element {
    let tokens = ctx.tokens;
    let open_chat = || {
        primary_chat_id.map(|chat_id| {
            CardsAction::ShowSideChat {
                decision_id: decision_id.to_string(),
                chat_id: Some(chat_id.to_string()),
            }
            .into()
        })
    };
    let mut stack = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));

    for (block_idx, block) in inline_diff.blocks.iter().enumerate() {
        let key = format!("{artifact_id}:{section_id}:{block_idx}");
        let el = match block {
            PlanDiffBlock::Unchanged(md) => {
                runnable_markdown(ctx, format!("plan-inline-u:{key}"), task_id, md)
            }
            PlanDiffBlock::Added(md) => diff_bar_wrap(
                tokens.success,
                tokens.success.with_alpha(0.06),
                runnable_markdown(ctx, format!("plan-inline-a:{key}"), task_id, md),
                open_chat(),
            ),
            PlanDiffBlock::Removed(md) => {
                let expanded = ctx.state.is_diff_block_expanded(&key);
                let toggle_id = format!("plan-inline-removed-toggle-{key}");
                let toggle_hovered = ctx.is_hovered(&toggle_id);
                let first_line = strip_for_plain_text(
                    md.lines()
                        .find(|line| !line.trim().is_empty())
                        .unwrap_or("")
                        .trim(),
                );
                let header = Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .align(Align::Center)
                            .gap(8.0)
                            .shrink(0.0),
                    )
                    .child(
                        label(
                            format!("− {first_line}"),
                            12.0,
                            FontWeight::Regular,
                            tokens.text_muted,
                        )
                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0).shrink(1.0))
                        .ellipsis(),
                    )
                    .child(
                        Element::row(Role::Button)
                            .with_test_id(&toggle_id)
                            .with_label(if expanded { "Hide" } else { "Expand" })
                            .with_action(CardsAction::ToggleInlineDiffBlock { key: key.clone() }.into())
                            .with_focusable(true)
                            .with_focused(ctx.is_focused(&toggle_id))
                            .with_cursor(CursorKind::Pointer)
                            .with_style(
                                LayoutStyle::row()
                                    .padding(Edges::xy(6.0, 2.0))
                                    .align(Align::Center)
                                    .shrink(0.0),
                            )
                            .with_radius(4.0)
                            .with_background(if toggle_hovered {
                                tokens.bg_surface_hover
                            } else {
                                Color::TRANSPARENT
                            })
                            .child(label(
                                if expanded { "Hide" } else { "Expand" },
                                11.0,
                                FontWeight::Medium,
                                if toggle_hovered {
                                    tokens.text_strong
                                } else {
                                    tokens.text_secondary
                                },
                            )),
                    );
                let mut inner = Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
                    .child(header);
                if expanded {
                    inner = inner.child(markdown(
                        ctx,
                        format!("plan-inline-rem:{key}"),
                        task_id,
                        md,
                    ));
                }
                diff_bar_wrap(
                    tokens.danger,
                    tokens.danger.with_alpha(0.06),
                    inner,
                    None,
                )
                .with_test_id(format!("plan-inline-removed-{key}"))
            }
            PlanDiffBlock::Modified {
                old_text,
                new_text,
                words,
            } => {
                if old_text.trim_start().starts_with("```")
                    || new_text.trim_start().starts_with("```")
                {
                    render_code_diff(ctx, old_text, new_text)
                } else if let Some(table) = diff_markdown_table(old_text, new_text) {
                    render_table_diff(ctx, task_id, &key, &table)
                } else if word_similarity(words) >= 0.50 {
                    diff_bar_wrap(
                        tokens.success,
                        tokens.success.with_alpha(0.04),
                        render_word_diff(ctx, task_id, &key, old_text, new_text),
                        open_chat(),
                    )
                } else {
                    let expanded = ctx.state.is_diff_block_expanded(&key);
                    let toggle_id = format!("plan-inline-before-toggle-{key}");
                    let toggle_hovered = ctx.is_hovered(&toggle_id);
                    let badge = Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(6.0, 1.0))
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_background(tokens.success.with_alpha(0.16))
                        .with_radius(4.0)
                        .child(label(
                            "Rewritten",
                            10.5,
                            FontWeight::SemiBold,
                            tokens.success,
                        ));
                    let toggle_btn = Element::row(Role::Button)
                        .with_test_id(&toggle_id)
                        .with_label(if expanded {
                            "Hide before"
                        } else {
                            "Show before"
                        })
                        .with_action(CardsAction::ToggleInlineDiffBlock { key: key.clone() }.into())
                        .with_focusable(true)
                        .with_focused(ctx.is_focused(&toggle_id))
                        .with_cursor(CursorKind::Pointer)
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(6.0, 2.0))
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_radius(4.0)
                        .with_background(if toggle_hovered {
                            tokens.bg_surface_hover
                        } else {
                            Color::TRANSPARENT
                        })
                        .child(label(
                            if expanded {
                                "Hide before"
                            } else {
                                "Show before"
                            },
                            11.0,
                            FontWeight::Medium,
                            if toggle_hovered {
                                tokens.text_strong
                            } else {
                                tokens.text_secondary
                            },
                        ));
                    let head = Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .align(Align::Center)
                                .gap(8.0)
                                .shrink(0.0),
                        )
                        .child(badge)
                        .child(spacer())
                        .child(toggle_btn);
                    let mut inner = Element::column(Role::Region)
                        .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
                        .child(head)
                        .child(runnable_markdown(
                            ctx,
                            format!("plan-inline-rw:{key}"),
                            task_id,
                            new_text,
                        ));
                    if expanded {
                        inner = inner.child(
                            Element::column(Role::Region)
                                .with_style(
                                    LayoutStyle::column()
                                        .w_full()
                                        .padding(Edges::xy(10.0, 8.0))
                                        .gap(4.0)
                                        .shrink(0.0),
                                )
                                .with_background(tokens.danger.with_alpha(0.06))
                                .with_border(Border::new(1.0, tokens.danger.with_alpha(0.2)))
                                .with_radius(6.0)
                                .child(label(
                                    "Previous",
                                    10.5,
                                    FontWeight::SemiBold,
                                    tokens.danger,
                                ))
                                .child(markdown(
                                    ctx,
                                    format!("plan-inline-prev:{key}"),
                                    task_id,
                                    old_text,
                                )),
                        );
                    }
                    diff_bar_wrap(
                        tokens.success,
                        tokens.success.with_alpha(0.06),
                        inner,
                        None,
                    )
                }
            }
        };
        stack = stack.child(el);
    }

    stack
}

pub(super) fn plan_document_scope(
    ctx: &RenderCtx<'_>,
    card_id: &str,
    decision_id: &str,
) -> (String, Option<&'static str>) {
    let reading = ctx.state.plan_reading(decision_id);
    let view = ctx.state.features.cards.plan_view.as_ref();
    let section = view.and_then(|view| {
        let first = ctx.state.plan_default_section(decision_id, view);
        ctx.state
            .plan_open_section(decision_id, view)
            .filter(|open| Some(open) != first.as_ref())
    });
    match section {
        _ if reading.all_sections => (format!("{card_id}:all"), Some("plan-section-tabs")),
        Some(section) => (
            format!("{card_id}:section:{section}"),
            reading.chose_section().then_some("plan-section-tabs"),
        ),
        None => (card_id.to_string(), None),
    }
}

pub(crate) fn plan_sections(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    task_id: &str,
    older: Option<Element>,
) -> Option<(Element, Option<Element>)> {
    let view = ctx.state.features.cards.plan_view.as_ref()?;
    let reading = ctx.state.plan_reading(decision_id);
    let sections = ctx.state.plan_visible_sections(decision_id, view);
    let open = ctx.state.plan_open_section(decision_id, view);
    let side_chat_section = ctx.state.plan_side_chat_section_id(decision_id, view);
    let previous = view.previous_version;
    let inline_overlay = view.inline_overlay();
    let inline_mode = ctx.state.inline_plan_view(decision_id);
    let has_stepper = ctx
        .state
        .decision_by_id(decision_id)
        .is_some_and(|d| ctx.state.plan_has_stepper(d));
    let mut body = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0));
    let top_settled = (!has_stepper)
        .then(|| settled_edits_pill(ctx, decision_id))
        .flatten();
    if inline_overlay.is_some() || top_settled.is_some() {
        let mut bar = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(0.0, 0.0, 8.0, 0.0))
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(spacer());
        if let Some(pill) = top_settled {
            bar = bar.child(pill);
        }
        if inline_overlay.is_some() {
            bar = bar.child(inline_view_segmented(ctx, decision_id, inline_mode));
        }
        body = body.child(bar);
    }
    if let Some(previous) = previous {
        body = body.child(revision_bar(ctx, decision_id, view, previous));
        if reading.summary_open && view.changed() > 0 {
            return Some((body.child(summary(ctx, view, previous)), None));
        }
        if sections.is_empty() {
            let unchanged = paragraph(
                format!("No changes since v{previous}."),
                12.5,
                ctx.tokens.text_muted,
                1.45,
            );
            return Some((body.child(unchanged), None));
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
                let inline_diff = view.inline_section_diff(&section.id);
                let text = if inline_overlay.is_some() {
                    match inline_mode {
                        InlinePlanViewMode::Base => {
                            let base_body = inline_diff
                                .and_then(|d| d.previous_body.as_deref())
                                .unwrap_or(&section.body);
                            markdown(
                                ctx,
                                format!("plan-section-base:{}:{}", view.artifact_id, section.id),
                                task_id,
                                base_body,
                            )
                        }
                        InlinePlanViewMode::Clean => runnable_markdown(
                            ctx,
                            format!("plan-section:{}:{}", view.artifact_id, section.id),
                            task_id,
                            &section.body,
                        ),
                        InlinePlanViewMode::Diff => match inline_diff
                            .filter(|d| d.status != PlanSectionStatus::Unchanged)
                        {
                            Some(diff) => render_inline_diff_blocks(
                                ctx,
                                decision_id,
                                task_id,
                                &view.artifact_id,
                                &section.id,
                                diff,
                                view.chat_ids_for_section(&section.id)
                                    .first()
                                    .map(String::as_str),
                            ),
                            None => runnable_markdown(
                                ctx,
                                format!("plan-section:{}:{}", view.artifact_id, section.id),
                                task_id,
                                &section.body,
                            ),
                        },
                    }
                } else {
                    runnable_markdown(
                        ctx,
                        format!("plan-section:{}:{}", view.artifact_id, section.id),
                        task_id,
                        &section.body,
                    )
                };
                let links = decision_links(ctx, view, &section.id);
                let has_links = !links.is_empty();
                let mut sec_head = split_wrapping_row(8.0)
                    .child(heading(ctx, &view.artifact_id, section));
                sec_head.style.flex_shrink = 0.0;
                if has_links {
                    sec_head = sec_head.child(wrapping_row(6.0).children(links));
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
    let pager = position
        .filter(|_| sections.len() > 1 && !reading.all_sections)
        .map(|at| pager(ctx, decision_id, &sections, at, older));
    let quotes = ctx.state.plan_highlight_quotes(decision_id);
    highlight_text(&mut body, &quotes, ctx.tokens.warning.with_alpha(0.24));
    Some((body, pager))
}
