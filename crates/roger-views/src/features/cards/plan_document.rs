use super::plan_replies::{markdown, runnable_markdown};
use super::plan_side_chats::settled_edits_pill;
use super::plan_steps::inline_decision_panel;
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, CardsAction, Color, CursorKind, DocumentsAction, Edges, FontKind,
    FontWeight, IconKind, InlinePlanViewMode, ResolvedTokens, RichText, Role,
    Selectable, SpanChip, TextAlign, TextSpan, TextStyle, UiAction,
};
use roger_kit::rich::{highlight_text, MarkdownView};
use roger_kit::{
    button, chip_toggle, divider, label, mono_line, paragraph, spacer, split_wrapping_row, wrapping_row, ButtonVariant,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{
    OrchDecision, OrchDecisionQuestion, OrchPlanChangeSummary, PlanChangeKind,
};
use roger_state::features::cards::plan_document::PlanDocumentView;
use roger_state::PlanStage;
use roger_state::logic::plan::plan_card::{plan_questions, settled_answer_label};
use roger_state::logic::plan::plan_diff::{
    diff_code_block, diff_markdown_table, word_similarity, CodeBlockDiff, DiffCodeLineKind,
    DiffTableRowKind, PlanDiffBlock, PlanDiffSection, PlanSectionStatus, TableDiff, WordChange,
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

struct SectionMarks {
    badge: Option<String>,
    changed: bool,
    touched: bool,
    replying: bool,
    notes: Vec<String>,
}

fn section_marks(
    view: &PlanDocumentView,
    section: &PlanDisplaySection,
    side_chat_section: Option<&str>,
) -> SectionMarks {
    let asked = view.decisions_in(&section.id);
    let replying =
        view.has_open_reply(&section.id) || side_chat_section == Some(section.id.as_str());
    let mut notes: Vec<String> = asked
        .iter()
        .map(|(at, prompt)| format!("Decision {}: {prompt}", at + 1))
        .collect();
    if replying {
        notes.push("Has open reply".to_string());
    }
    SectionMarks {
        badge: match asked {
            [] => None,
            [(at, _)] => Some(format!("D{}", at + 1)),
            several => Some(format!("{}D", several.len())),
        },
        changed: view.previous_version.is_some() && section.status != PlanSectionStatus::Unchanged,
        touched: !view.chat_ids_for_section(&section.id).is_empty(),
        replying,
        notes,
    }
}

fn mark_dot(color: Color) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
        .with_background(color)
        .with_radius(2.5)
}

fn detail_row(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    index: usize,
    section: &PlanDisplaySection,
    marks: &SectionMarks,
    expanded: bool,
) -> Element {
    let tokens = ctx.tokens;
    let name = section_name(section);
    let test_id = format!("plan-section-{index}");
    let lit = ctx.is_hovered(&test_id) || ctx.is_focused(&test_id);
    let mut accessible = if marks.changed {
        format!("• {name}")
    } else {
        name.to_string()
    };
    if let Some(tag) = &marks.badge {
        accessible.push_str(&format!(" · {tag}"));
    }
    if !marks.notes.is_empty() {
        accessible.push_str(&format!(", {}", marks.notes.join(" · ")));
    }
    let mut line = Element::row(Role::Button)
        .with_test_id(&test_id)
        .with_label(accessible)
        .with_selected(expanded)
        .with_action(
            CardsAction::TogglePlanSection {
                decision_id: decision_id.to_string(),
                section_id: section.id.clone(),
            }
            .into(),
        )
        .with_focusable(true)
        .with_focused(ctx.is_focused(&test_id))
        .with_cursor(CursorKind::Pointer)
        .with_radius(6.0)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(0.0, 9.0))
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(ctx.rotated_icon(
            format!("plan-section-chev:{decision_id}:{}", section.id),
            IconKind::ChevronRight,
            if lit { tokens.text_strong } else { tokens.text_muted },
            13.0,
            if expanded {
                std::f32::consts::FRAC_PI_2
            } else {
                0.0
            },
            100,
        ))
        .child(
            label(
                name,
                13.0,
                FontWeight::Medium,
                if lit || expanded {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
            )
            .ellipsis(),
        );
    if let Some(tag) = &marks.badge {
        line = line.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().px(4.0).align(Align::Center).shrink(0.0))
                .with_background(tokens.bg_surface_hover)
                .with_radius(6.0)
                .child(mono_line(tag.as_str(), 10.0, tokens.text_secondary)),
        );
    }
    if marks.changed {
        line = line.child(mark_dot(tokens.accent_text));
    }
    if marks.touched {
        line = line.child(mark_dot(tokens.success));
    } else if marks.replying {
        line = line.child(mark_dot(tokens.warning));
    }
    if !marks.notes.is_empty() {
        line = line.with_tooltip(marks.notes.join(" · "));
    }
    line
}

pub(super) fn open_decisions(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    task_id: &str,
) -> Option<Element> {
    let tokens = ctx.tokens;
    let decision = ctx.state.decision_by_id(decision_id)?;
    let questions = plan_questions(decision);
    if questions.is_empty() {
        return None;
    }
    let mut list = Element::column(Role::Region)
        .with_test_id("plan-open-decisions")
        .with_label("Open decisions")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(0.0, 12.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .child(
            label("Open decisions", 14.0, FontWeight::SemiBold, tokens.text_strong)
                .with_letter_spacing_em(-0.012)
                .with_role(Role::Heading),
        );
    let open = match ctx.state.plan_stage(decision) {
        PlanStage::Question { index, .. } => Some(index),
        PlanStage::Document | PlanStage::Approve => None,
    };
    for (index, question) in questions.into_iter().enumerate() {
        list = list.child(decision_row(
            ctx,
            decision,
            task_id,
            index,
            question,
            open == Some(index),
        ));
    }
    Some(list)
}

fn decision_row(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    task_id: &str,
    index: usize,
    question: &OrchDecisionQuestion,
    expanded: bool,
) -> Element {
    let tokens = ctx.tokens;
    let test_id = format!("plan-open-decision-{index}");
    let lit = ctx.is_hovered(&test_id) || ctx.is_focused(&test_id);
    let prompt = strip_for_plain_text(&question.prompt);
    let answers = ctx.state.answers(&decision.id);
    let answer = answers.get(&question.id);
    let files = ctx.state.question_attachments(&decision.id, &question.id);
    let chosen = ctx
        .state
        .plan_question_answered(&decision.id, question)
        .then(|| settled_answer_label(question, answer, &files));
    let updated = ctx
        .state
        .features
        .cards
        .plan_view
        .as_ref()
        .is_some_and(|view| !view.chat_ids_for_question(&question.id).is_empty());

    let mut title = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(9.0).align(Align::Center))
        .child(
            mono_line(
                format!("D{}", index + 1),
                11.0,
                if chosen.is_some() {
                    tokens.success
                } else {
                    tokens.warning
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        )
        .child(
            label(
                if expanded {
                    format!("Decision {}", index + 1)
                } else {
                    prompt.clone()
                },
                13.0,
                FontWeight::Regular,
                if chosen.is_some() || expanded {
                    tokens.text_secondary
                } else {
                    tokens.text_primary
                },
            )
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0))
            .ellipsis(),
        );
    if updated {
        title = title.child(mark_dot(tokens.success));
    }
    title = title.child(Element::icon(
        if expanded {
            IconKind::ChevronUp
        } else {
            IconKind::ChevronDown
        },
        tokens.text_muted,
        12.0,
    ));

    let accessible = match chosen {
        _ if expanded => format!("Decision {}", index + 1),
        Some(chosen) => format!("Decision {}: {prompt} Answer: {chosen}", index + 1),
        None => format!("Decision {}: {prompt}", index + 1),
    };
    let mut head = Element::column(Role::Button)
        .with_test_id(&test_id)
        .with_label(accessible)
        .with_selected(expanded)
        .with_tooltip(if expanded {
            "Collapse".to_string()
        } else {
            prompt
        })
        .with_action(UiAction::SetPlanStep(if expanded { 0 } else { index + 1 }))
        .with_focusable(true)
        .with_focused(ctx.is_focused(&test_id))
        .with_cursor(CursorKind::Pointer)
        .with_radius(8.0)
        .with_background(if lit {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(10.0, 7.0))
                .gap(4.0)
                .shrink(0.0),
        )
        .child(title);
    if let Some(chosen) = chosen.filter(|_| !expanded) {
        let mut lines = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(0.0, 0.0, 0.0, 23.0))
                    .gap(2.0),
            )
            .child(paragraph(chosen, 13.0, tokens.text_strong, 1.35));
        if let Some(note) = answer
            .filter(|answer| !answer.is_custom())
            .map(|answer| answer.note.trim())
            .filter(|note| !note.is_empty())
        {
            lines = lines.child(paragraph(format!("Note: {note}"), 11.0, tokens.warning, 1.4));
        }
        head = head.child(lines);
    }

    let mut row = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .with_radius(8.0)
        .with_border(Border::new(
            1.0,
            if lit || expanded {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .child(head);
    if expanded {
        row = row.children(inline_decision_panel(ctx, decision, task_id, question));
    }
    row
}

fn details_head(ctx: &RenderCtx<'_>, decision_id: &str, all: bool) -> Element {
    let tokens = ctx.tokens;
    let test_id = "plan-all-sections";
    let hovered = ctx.is_hovered(test_id);
    let text = if all { "Collapse all" } else { "Expand all" };
    let toggle = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_selected(all)
        .with_action(CardsAction::TogglePlanSections(decision_id.to_string()).into())
        .with_focusable(true)
        .with_focused(ctx.is_focused(test_id))
        .with_cursor(CursorKind::Pointer)
        .with_radius(6.0)
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(
            text,
            11.0,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_muted
            },
        ));
    let mut head = row()
        .child(label(
            "Plan details",
            11.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(toggle);
    head.style = head.style.padding(Edges::new(12.0, 0.0, 4.0, 0.0));
    head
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
    titled: bool,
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
        .children(titled.then(|| heading(ctx, &view.artifact_id, section)))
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

const CODE_DIFF_CONTEXT_LINES: usize = 3;
const CODE_DIFF_MIN_COLLAPSE: usize = 4;

fn code_diff_visible_mask(diff: &CodeBlockDiff) -> Vec<bool> {
    let len = diff.lines.len();
    let has_changes = diff
        .lines
        .iter()
        .any(|line| line.kind != DiffCodeLineKind::Context);
    if !has_changes {
        return vec![true; len];
    }
    let mut keep = vec![false; len];
    let mut since_change = usize::MAX / 2;
    for (i, line) in diff.lines.iter().enumerate() {
        if line.kind != DiffCodeLineKind::Context {
            since_change = 0;
            keep[i] = true;
        } else {
            since_change = since_change.saturating_add(1);
            if since_change <= CODE_DIFF_CONTEXT_LINES {
                keep[i] = true;
            }
        }
    }
    let mut until_change = usize::MAX / 2;
    for (i, line) in diff.lines.iter().enumerate().rev() {
        if line.kind != DiffCodeLineKind::Context {
            until_change = 0;
            keep[i] = true;
        } else {
            until_change = until_change.saturating_add(1);
            if until_change <= CODE_DIFF_CONTEXT_LINES {
                keep[i] = true;
            }
        }
    }
    keep
}

fn render_code_diff_line(
    tokens: &ResolvedTokens,
    kind: DiffCodeLineKind,
    text: &str,
) -> Element {
    let (bg, marker, marker_color, text_color) = match kind {
        DiffCodeLineKind::Context => (
            Color::TRANSPARENT,
            " ",
            tokens.text_muted,
            tokens.text_secondary,
        ),
        DiffCodeLineKind::Removed => (
            tokens.danger.with_alpha(0.10),
            "-",
            tokens.danger,
            tokens.text_secondary,
        ),
        DiffCodeLineKind::Added => (
            tokens.success.with_alpha(0.10),
            "+",
            tokens.success,
            tokens.text_primary,
        ),
    };
    let display_text = if text.is_empty() { " " } else { text };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(6.0, 1.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_radius(3.0)
        .child(mono_line(marker, 11.5, marker_color))
        .child(
            Element::text(
                display_text,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.5,
                    weight: FontWeight::Regular,
                    line_height: 1.4,
                    color: text_color,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        )
}

fn render_code_diff(ctx: &RenderCtx<'_>, key: &str, diff: &CodeBlockDiff) -> Element {
    let tokens = ctx.tokens;
    let expanded = ctx.state.is_diff_block_expanded(key);
    let keep = code_diff_visible_mask(diff);
    let mut has_collapsible = false;
    let mut scan = 0;
    while scan < keep.len() {
        if !keep[scan] {
            let start = scan;
            while scan < keep.len() && !keep[scan] {
                scan += 1;
            }
            if scan - start >= CODE_DIFF_MIN_COLLAPSE {
                has_collapsible = true;
                break;
            }
        } else {
            scan += 1;
        }
    }

    let mut card = Element::column(Role::Region)
        .with_test_id(format!("plan-inline-code-{key}"))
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

    if diff.language.is_some() || (expanded && has_collapsible) {
        let mut head = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(0.0, 4.0, 4.0, 6.0))
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            );
        if let Some(lang) = diff.language.as_deref() {
            head = head.child(mono_line(lang, 10.5, tokens.text_muted));
        }
        if expanded && has_collapsible {
            let toggle_id = format!("plan-inline-code-collapse-{key}");
            let hovered = ctx.is_hovered(&toggle_id);
            head = head.child(spacer()).child(
                Element::row(Role::Button)
                    .with_test_id(&toggle_id)
                    .with_label("Collapse unchanged")
                    .with_action(CardsAction::ToggleInlineDiffBlock {
                        key: key.to_string(),
                    }
                    .into())
                    .with_focusable(true)
                    .with_focused(ctx.is_focused(&toggle_id))
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(6.0, 1.0))
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_radius(4.0)
                    .with_background(if hovered {
                        tokens.bg_surface_hover
                    } else {
                        Color::TRANSPARENT
                    })
                    .child(label(
                        "Collapse unchanged",
                        10.5,
                        FontWeight::Medium,
                        if hovered {
                            tokens.text_strong
                        } else {
                            tokens.text_muted
                        },
                    )),
            );
        }
        card = card.child(head);
    }

    let mut i = 0;
    while i < diff.lines.len() {
        if !expanded && !keep[i] {
            let start = i;
            while i < diff.lines.len() && !keep[i] {
                i += 1;
            }
            let count = i - start;
            if count >= CODE_DIFF_MIN_COLLAPSE {
                let toggle_id = format!("plan-inline-code-expand-{key}-{start}");
                let hovered = ctx.is_hovered(&toggle_id);
                let text = format!("⋯ {count} unchanged lines");
                card = card.child(
                    Element::row(Role::Button)
                        .with_test_id(&toggle_id)
                        .with_label(text.clone())
                        .with_action(
                            CardsAction::ToggleInlineDiffBlock {
                                key: key.to_string(),
                            }
                            .into(),
                        )
                        .with_focusable(true)
                        .with_focused(ctx.is_focused(&toggle_id))
                        .with_cursor(CursorKind::Pointer)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .padding(Edges::xy(6.0, 2.0))
                                .gap(6.0)
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_background(if hovered {
                            tokens.bg_surface_hover
                        } else {
                            tokens.bg_surface
                        })
                        .with_radius(3.0)
                        .child(mono_line(
                            text,
                            10.5,
                            if hovered {
                                tokens.text_primary
                            } else {
                                tokens.text_muted
                            },
                        )),
                );
                continue;
            }
            for line in &diff.lines[start..i] {
                card = card.child(render_code_diff_line(tokens, line.kind, &line.text));
            }
        } else {
            let line = &diff.lines[i];
            card = card.child(render_code_diff_line(tokens, line.kind, &line.text));
            i += 1;
        }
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
                if let Some(code_diff) = diff_code_block(old_text, new_text) {
                    render_code_diff(ctx, &key, &code_diff)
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
) -> (String, Option<String>) {
    match ctx.state.plan_reading(decision_id).focus() {
        Some(section) => (
            format!("{card_id}:section:{section}"),
            Some(section.to_string()),
        ),
        None => (card_id.to_string(), None),
    }
}

struct Sheet<'a> {
    decision_id: &'a str,
    task_id: &'a str,
    view: &'a PlanDocumentView,
    side_chat_section: Option<String>,
}

fn section_body(ctx: &RenderCtx<'_>, sheet: &Sheet<'_>, section: &PlanDisplaySection) -> Element {
    let Sheet {
        decision_id,
        task_id,
        view,
        ..
    } = *sheet;
    let inline_overlay = view.inline_overlay();
    let inline_mode = ctx.state.inline_plan_view(decision_id);
    let inline_diff = view.inline_section_diff(&section.id);
    if inline_overlay.is_some() {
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
    }
}

fn section_frame(
    ctx: &RenderCtx<'_>,
    sheet: &Sheet<'_>,
    section: &PlanDisplaySection,
    padding: f32,
) -> Element {
    let frame = Element::column(Role::Region).with_test_id(&section.id);
    let style = LayoutStyle::column().gap(9.0).shrink(0.0);
    if sheet.side_chat_section.as_deref() != Some(section.id.as_str()) {
        return frame.with_style(style.w_full().padding(Edges::xy(0.0, padding)));
    }
    let tint = ctx.tokens.accent_soft;
    frame
        .with_style(
            style
                .margin(Edges::xy(-22.0, 0.0))
                .padding(Edges::xy(22.0, padding)),
        )
        .with_background(tint.with_alpha(tint.a * 0.32))
}

fn compared_with(ctx: &RenderCtx<'_>, sheet: &Sheet<'_>) -> Option<usize> {
    let comparing = ctx.state.plan_reading(sheet.decision_id).comparing;
    sheet.view.previous_version.filter(|_| comparing)
}

fn pinned_section(
    ctx: &RenderCtx<'_>,
    sheet: &Sheet<'_>,
    section: &PlanDisplaySection,
) -> Element {
    let frame = section_frame(ctx, sheet, section, 12.0);
    if let Some(previous) = compared_with(ctx, sheet) {
        return frame.child(compared(ctx, sheet.task_id, sheet.view, previous, section, true));
    }
    let mut title = wrapping_row(7.0).child(heading(ctx, &sheet.view.artifact_id, section));
    let revised = sheet.view.previous_version.is_some();
    if revised && section.status != PlanSectionStatus::Unchanged {
        title = title.child(label(
            "Changed",
            11.0,
            FontWeight::Medium,
            ctx.tokens.accent_text,
        ));
    }
    let mut head = split_wrapping_row(8.0).child(title);
    head.style.flex_shrink = 0.0;
    let links = decision_links(ctx, sheet.view, &section.id);
    if !links.is_empty() {
        head = head.child(wrapping_row(6.0).children(links));
    }
    frame.child(head).child(section_body(ctx, sheet, section))
}

fn detail_section(
    ctx: &RenderCtx<'_>,
    sheet: &Sheet<'_>,
    index: usize,
    section: &PlanDisplaySection,
) -> Element {
    let expanded = ctx
        .state
        .plan_section_expanded(sheet.decision_id, sheet.view, section);
    let marks = section_marks(sheet.view, section, sheet.side_chat_section.as_deref());
    let frame = section_frame(ctx, sheet, section, 0.0).child(detail_row(
        ctx,
        sheet.decision_id,
        index,
        section,
        &marks,
        expanded,
    ));
    if !expanded {
        return frame;
    }
    let mut content = column();
    content.style = content.style.padding(Edges::new(0.0, 0.0, 14.0, 20.0));
    if let Some(previous) = compared_with(ctx, sheet) {
        return frame.child(content.child(compared(
            ctx,
            sheet.task_id,
            sheet.view,
            previous,
            section,
            false,
        )));
    }
    let links = decision_links(ctx, sheet.view, &section.id);
    if !links.is_empty() {
        content = content.child(wrapping_row(6.0).children(links));
    }
    frame.child(content.child(section_body(ctx, sheet, section)))
}

pub(crate) fn plan_sections(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
    task_id: &str,
) -> Option<Element> {
    let view = ctx.state.features.cards.plan_view.as_ref()?;
    let reading = ctx.state.plan_reading(decision_id);
    let details = ctx.state.plan_detail_sections(decision_id, view);
    let sheet = Sheet {
        decision_id,
        task_id,
        view,
        side_chat_section: ctx.state.plan_side_chat_section_id(decision_id, view),
    };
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
        let deciding = ctx
            .state
            .decision_by_id(decision_id)
            .is_some_and(|d| matches!(ctx.state.plan_stage(d), PlanStage::Question { .. }));
        if reading.summary_open && !deciding && view.changed() > 0 {
            return Some(body.child(summary(ctx, view, previous)));
        }
        if view.changed() == 0 && ctx.state.plan_shows_changes_only(decision_id, view) {
            body = body.child(paragraph(
                format!("No changes since v{previous}."),
                12.5,
                ctx.tokens.text_muted,
                1.45,
            ));
        }
    }
    let pinned = |sections: &[PlanDisplaySection]| -> Vec<Element> {
        sections
            .iter()
            .filter(|section| reading.comparing || section.status != PlanSectionStatus::Removed)
            .map(|section| pinned_section(ctx, &sheet, section))
            .collect()
    };
    let overview = if reading.overview_open {
        let shown: Vec<PlanDisplaySection> = ctx
            .state
            .plan_overview_sections(decision_id, view)
            .into_iter()
            .cloned()
            .collect();
        pinned(&shown)
    } else {
        Vec::new()
    };
    let blocks = overview
        .into_iter()
        .chain(pinned(&view.outline.contracts))
        .chain(open_decisions(ctx, decision_id, task_id))
        .chain(pinned(&view.outline.risks));
    for (index, block) in blocks.enumerate() {
        if index > 0 {
            body = body.child(divider(ctx.tokens));
        }
        body = body.child(block);
    }
    if !details.is_empty() {
        body = body.child(divider(ctx.tokens));
        if details.len() > 1 {
            let all = ctx.state.plan_all_expanded(decision_id, view);
            body = body.child(details_head(ctx, decision_id, all));
        }
        for (index, section) in details.into_iter().enumerate() {
            body = body.child(detail_section(ctx, &sheet, index, section));
        }
    }
    let quotes = ctx.state.plan_highlight_quotes(decision_id);
    highlight_text(&mut body, &quotes, ctx.tokens.warning.with_alpha(0.24));
    Some(body)
}
