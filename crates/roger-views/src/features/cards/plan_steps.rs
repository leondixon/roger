use super::artifacts::build_plan_artifact_stage;
use super::catch_up::catch_up_block_padded;
use super::decision::decision_option_list_with;
use super::note::make_selectable;
use super::plan::plan_build_model_row;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, Edges, FontKind, FontWeight, IconKind, ResolvedTokens, Role,
    TextAlign, TextStyle, UiAction,
};
use roger_kit::{divider, label, rich::MarkdownView, scroll_area, scroll_scope, spacer};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::OrchDecision;
use roger_state::logic::plan::plan_card::plan_questions;
use roger_state::{DeckCard, PlanStage};

fn inline_code_pill(code: &str, tokens: &ResolvedTokens) -> Element {
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 1.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0)
        .child(Element::text(
            code,
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::Regular,
                line_height: 1.35,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: false,
            },
        ))
}

pub(super) fn build_plan_step_decision(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    decision: Option<&OrchDecision>,
    bottom_clearance: f32,
) -> Element {
    let tokens = ctx.tokens;
    let mut container = scroll_scope(
        scroll_area(ctx.ui, "plan-decision-body", tokens),
        ctx.ui,
        format!("{}:{}", card.id, ctx.state.plan_step),
    )
    .with_style(
        LayoutStyle::column()
            .w_full()
            .padding(Edges::new(0.0, 0.0, bottom_clearance, 0.0))
            .grow(1.0)
            .shrink(1.0)
            .min_h(0.0)
            .clip(),
    );

    if let Some(dec) = decision {
        let questions = plan_questions(dec);
        let total_questions = questions.len();
        let (index, question) = match ctx.state.plan_stage(dec) {
            PlanStage::Question { index, question } => (index, Some(question)),
            PlanStage::Document | PlanStage::Approve => (0, None),
        };
        let question_text = question.map_or(card.subtitle.as_str(), |q| q.prompt.as_str());
        let resolved_context = (!ctx.state.connection.is_demo())
            .then(|| {
                let question = question?;
                let view = ctx.state.features.cards.plan_view.as_ref()?;
                view.context_for_question(question)
            })
            .flatten();
        let raw_heading = question
            .and_then(|q| q.section_heading.as_deref())
            .map(str::trim)
            .filter(|heading| !heading.is_empty());
        let section_heading = resolved_context
            .as_ref()
            .map(|context| context.heading.as_str())
            .or(raw_heading);

        let question_id = question.map_or(dec.id.as_str(), |q| q.id.as_str());
        let has_step_note = !ctx
            .state
            .step_note_value(&dec.id, question_id)
            .trim()
            .is_empty()
            || !ctx
                .state
                .question_attachments(&dec.id, question_id)
                .is_empty();

        let updated_chat_id = ctx
            .state
            .features
            .cards
            .plan_view
            .as_ref()
            .and_then(|view| view.chat_ids_for_question(question_id).first().cloned());

        let mut eyebrow = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(
                format!("Decision {} of {total_questions}", index + 1),
                11.0,
                FontWeight::SemiBold,
                tokens.accent_text,
            ));
        let mut eyebrow_right = Vec::new();
        if let Some(chat_id) = updated_chat_id {
            let badge_id = format!("plan-question-updated-{question_id}");
            let hovered = ctx.is_hovered(&badge_id);
            eyebrow_right.push(
                Element::row(Role::Button)
                    .with_test_id(&badge_id)
                    .with_label("Updated inline")
                    .with_tooltip("Open refinement chat for this decision")
                    .with_action(
                        CardsAction::ShowSideChat {
                            decision_id: dec.id.clone(),
                            chat_id: Some(chat_id),
                        }
                        .into(),
                    )
                    .with_focusable(true)
                    .with_focused(ctx.is_focused(&badge_id))
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(7.0, 2.0))
                            .gap(5.0)
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(if hovered {
                        tokens.success.with_alpha(0.22)
                    } else {
                        tokens.success.with_alpha(0.14)
                    })
                    .with_radius(999.0)
                    .child(
                        Element::container(Role::Region)
                            .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                            .with_background(tokens.success)
                            .with_radius(2.5),
                    )
                    .child(label(
                        "Updated inline",
                        10.5,
                        FontWeight::Medium,
                        tokens.success,
                    )),
            );
        }
        if has_step_note {
            eyebrow_right.push(label(
                "Note queued",
                11.0,
                FontWeight::Medium,
                tokens.warning,
            ));
        }
        if !eyebrow_right.is_empty() {
            eyebrow = eyebrow.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().align(Align::Center).gap(8.0).shrink(0.0))
                    .children(eyebrow_right),
            );
        }

        let header = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(20.0, 22.0, 16.0, 22.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .child(eyebrow)
            .child(
                make_selectable(
                    crate::features::status_chips::status_linked_text(
                        ctx,
                        &card.task_id,
                        question_text,
                        TextStyle {
                            font: FontKind::Sans,
                            size: 17.0,
                            weight: FontWeight::SemiBold,
                            line_height: 1.32,
                            color: tokens.text_strong,
                            align: TextAlign::Left,
                            wrap: true,
                        },
                        false,
                    )
                    .with_letter_spacing_em(-0.018)
                    .with_role(Role::Heading),
                    format!("plan-question-{}-{}", dec.id, question_id),
                ),
            );

        let view_in_plan_hovered = ctx.is_hovered("plan-view-in-plan");
        let view_in_plan_fg = if view_in_plan_hovered {
            tokens.text_strong
        } else {
            tokens.text_muted
        };
        let mut view_in_plan_btn = Element::row(Role::Button)
            .with_test_id("plan-view-in-plan")
            .with_label("View in Plan")
            .with_action(
                CardsAction::ViewInPlan {
                    decision_id: dec.id.clone(),
                    heading: section_heading.map(str::to_string),
                }
                .into(),
            )
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(6.0, 3.0))
                    .gap(4.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .child(label("View in Plan", 11.0, FontWeight::Medium, view_in_plan_fg))
            .child(Element::icon(IconKind::ArrowUpRight, view_in_plan_fg, 11.0));
        if view_in_plan_hovered {
            view_in_plan_btn = view_in_plan_btn.with_background(tokens.bg_surface_hover);
        }

        let anchored_context = section_heading.map(|heading| {
            let parent_heading = resolved_context
                .as_ref()
                .and_then(|context| context.parent_heading.as_deref());
            let accessible_heading = match parent_heading {
                Some(parent) => format!("{parent} › {heading}"),
                None => heading.to_string(),
            };
            let mut anchored_top = Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
                .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 13.0))
                .child(label(
                    "Plan section",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_muted,
                ));
            if let Some(parent) = parent_heading {
                anchored_top = anchored_top.child(label(
                    format!("{parent} ›"),
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ));
            }
            let anchored_top = anchored_top
                .child(label(
                    heading,
                    11.0,
                    FontWeight::Medium,
                    tokens.text_primary,
                ))
                .child(spacer())
                .child(view_in_plan_btn);

            let mut anchored_context = Element::column(Role::Region)
                .with_test_id("plan-anchored-context")
                .with_label(format!("Plan section {accessible_heading}"))
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(22.0, 8.0))
                        .gap(6.0)
                        .shrink(0.0),
                )
                .child(anchored_top);
            if ctx.state.connection.is_demo() {
                let anchored_body = Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::new(0.0, 0.0, 0.0, 18.0))
                            .gap(5.0)
                            .align(Align::Center),
                    )
                    .child(inline_code_pill("totals", tokens))
                    .child(label(
                        "in",
                        12.0,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    ))
                    .child(inline_code_pill("src/cart.js", tokens))
                    .child(label(
                        "adds the fee after any discount.",
                        12.0,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    ));
                anchored_context = anchored_context.child(anchored_body);
            } else if let Some(context) = resolved_context
                .as_ref()
                .filter(|context| !context.body.trim().is_empty())
            {
                let marks = crate::features::status_chips::status_marks(ctx);
                let excerpt_key = format!("plan-excerpt-{}-{}-{}", dec.id, question_id, context.id);
                let doc_view = ctx.state.features.documents.view(&excerpt_key);
                let doc_key = excerpt_key.clone();
                let doc_task = card.task_id.clone();
                let events = move |event| {
                    Some(
                        roger_core::DocumentsAction::Event {
                            document: doc_key.clone(),
                            task_id: Some(doc_task.clone()),
                            chat_id: None,
                            event,
                        }
                        .into(),
                    )
                };
                let md = MarkdownView {
                    options: crate::features::status_chips::md_options(ctx),
                    statuses: Some(&marks),
                    events: Some(&events),
                    state: Some(&doc_view),
                    ..MarkdownView::new(&excerpt_key)
                };
                let excerpt_body = Element::column(Role::Region)
                    .with_test_id("plan-anchored-context-body")
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(4.0, 0.0, 4.0, 18.0))
                            .shrink(0.0),
                    )
                    .child(md.view(&context.body, tokens));
                anchored_context = anchored_context.child(excerpt_body);
            }
            anchored_context
        });

        let list = decision_option_list_with(ctx, dec, "Plan decision options", true, false)
            .child(divider(tokens));

        container = container
            .children(catch_up_block_padded(ctx, card))
            .child(header)
            .child(divider(tokens));
        if let Some(anchored_context) = anchored_context {
            container = container.child(anchored_context).child(divider(tokens));
        }
        container = container.child(list);
        if let Some(artifacts) = build_plan_artifact_stage(ctx, dec, &card.task_id, false) {
            container = container.child(artifacts);
        }
    }

    container
}

pub(super) fn build_plan_step_approve(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    decision: Option<&OrchDecision>,
    bottom_clearance: f32,
) -> Element {
    let tokens = ctx.tokens;
    let reread_hovered = ctx.is_hovered("plan-reread");
    let reread_fg = if reread_hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let mut reread_btn = Element::row(Role::Button)
        .with_test_id("plan-reread")
        .with_label("Re-read Plan")
        .with_action(UiAction::SetPlanStep(0))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 2.0))
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(4.0)
        .child(Element::icon(IconKind::FileText, reread_fg, 11.0))
        .child(label("Re-read Plan", 11.0, FontWeight::Medium, reread_fg));
    if reread_hovered {
        reread_btn = reread_btn.with_background(tokens.bg_surface_hover);
    }

    let questions_count = decision.map_or(0, |d| plan_questions(d).len());
    let show_reread = decision
        .is_some_and(|d| ctx.state.plan_has_stepper(d) && ctx.state.plan_is_document_first(d));
    let mut top_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            match questions_count {
                0 => "Plan ready for review".to_string(),
                1 => "Ready to approve · 1 decision settled".to_string(),
                count => format!("Ready to approve · {count} decisions settled"),
            },
            11.0,
            FontWeight::SemiBold,
            tokens.success,
        ));
    if show_reread {
        top_row = top_row.child(spacer()).child(reread_btn);
    }

    let summary_text = decision
        .and_then(|d| {
            let summary = d.summary.trim();
            if !summary.is_empty() {
                Some(summary)
            } else {
                let question = d.question.trim();
                (!question.is_empty()).then_some(question)
            }
        })
        .unwrap_or_default();

    let settled_header = (questions_count > 0).then(|| {
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(4.0, 0.0, 0.0, 0.0))
                    .align(Align::Center)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label(
                "Settled decisions",
                11.0,
                FontWeight::SemiBold,
                tokens.text_muted,
            ))
            .child(spacer())
            .child(label(
                "Click any row to change",
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            ))
    });

    let upper = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(20.0, 22.0, 12.0, 22.0))
                .gap(12.0)
                .shrink(0.0),
        )
        .child(top_row)
        .child(
            Element::text(
                card.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_role(Role::Heading),
        )
        .child(crate::features::status_chips::status_linked_text(
            ctx,
            &card.task_id,
            summary_text,
            TextStyle {
                font: FontKind::Sans,
                size: 13.0,
                weight: FontWeight::Regular,
                line_height: 1.45,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: true,
            },
            false,
        ))
        .children(settled_header);

    let mut body = scroll_scope(
        scroll_area(ctx.ui, "plan-approve-body", tokens),
        ctx.ui,
        card.id.as_str(),
    )
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(0.0, 0.0, bottom_clearance, 0.0))
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .children(catch_up_block_padded(ctx, card))
        .child(upper);

    if let Some(dec) = decision.filter(|_| questions_count > 0) {
        let answers = ctx.state.answers(&dec.id);
        let mut settled_list = Element::column(Role::List)
            .with_label("Settled decisions")
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(divider(tokens));
        for (index, question) in plan_questions(dec).into_iter().enumerate() {
            let answer = answers.get(&question.id);
            let q_files = ctx.state.question_attachments(&dec.id, &question.id);
            let failed_files = ctx.state.question_failed_attachments(&dec.id, &question.id);
            let option = answer.and_then(|a| question.options.iter().find(|o| o.id == a.option_id));
            let fallback = if q_files.is_empty() {
                "Not answered yet"
            } else {
                "See attached files"
            };
            let chosen = option
                .map(|option| option.label.as_str())
                .or_else(|| answer.map(|a| a.custom_text.trim()))
                .filter(|text| !text.is_empty())
                .unwrap_or(fallback);
            let heading = question
                .section_heading
                .as_deref()
                .filter(|heading| !heading.is_empty())
                .map(|heading| format!("· {heading}"))
                .unwrap_or_default();
            let row_id = format!("plan-settled-row-{index}");
            let row_hovered = ctx.is_hovered(&row_id);
            let line1 = Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(6.0))
                .child(label(
                    format!("{}. {}", index + 1, question.prompt),
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(label(
                    heading,
                    11.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                ))
                .child(spacer())
                .child(label(
                    "Edit",
                    11.0,
                    FontWeight::Medium,
                    if row_hovered {
                        tokens.text_primary
                    } else {
                        tokens.text_muted
                    },
                ));

            let mut settled_row = Element::column(Role::Button)
                .with_test_id(row_id)
                .with_label(format!("{}: {chosen}", question.prompt))
                .with_action(UiAction::SetPlanStep(index + 1))
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(22.0, 11.0))
                        .gap(4.0)
                        .shrink(0.0),
                )
                .child(line1)
                .child(label(
                    chosen,
                    13.0,
                    FontWeight::Medium,
                    tokens.text_strong,
                ));
            let note_text = answer
                .filter(|a| !a.is_custom())
                .map(|a| a.note.trim())
                .filter(|n| !n.is_empty());
            if let Some(note_text) = note_text {
                settled_row = settled_row.child(Element::text(
                    format!("Note: {note_text}"),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.warning,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                ));
            }
            if !q_files.is_empty() {
                let count = q_files.len();
                let noun = if count == 1 { "file" } else { "files" };
                settled_row = settled_row.child(Element::text(
                    format!("{count} {noun}"),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            }
            if failed_files > 0 {
                let noun = if failed_files == 1 { "file" } else { "files" };
                settled_row = settled_row.child(Element::text(
                    format!("{failed_files} {noun} failed to upload"),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.4,
                        color: tokens.danger,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ));
            }
            if row_hovered {
                settled_row = settled_row.with_background(tokens.bg_surface_hover);
            }
            settled_list = settled_list.child(settled_row).child(divider(tokens));
        }
        body = body.child(settled_list);
    } else if let Some(dec) = decision.filter(|d| !d.options.is_empty()) {
        body = body
            .child(decision_option_list_with(ctx, dec, "Plan options", false, false))
            .child(divider(tokens));
    }

    if let Some(artifacts) =
        decision.and_then(|dec| build_plan_artifact_stage(ctx, dec, &card.task_id, false))
    {
        body = body.child(artifacts);
    }

    if let Some(row) = decision.and_then(|dec| plan_build_model_row(ctx, dec, true)) {
        body = body.child(row);
    }

    body
}
