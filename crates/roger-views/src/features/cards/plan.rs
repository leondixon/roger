use super::artifacts::build_plan_artifact_stage;
use super::catch_up::catch_up_block;
use super::deck::{
    build_card_head, card_relations, deck_insets, deck_max_width, plan_side_chat,
    short_ticket_label,
};
use super::hold::hold_buttons;
use super::note::{
    floating_note_dock, floating_note_layer, floating_step_note, make_selectable,
    FLOATING_NOTE_CLEARANCE,
};
use super::plan_document::plan_sections;
use super::plan_editor::{plan_edit_button, plan_editor};
use super::plan_replies::{plan_reply_pane, plan_reply_strip};
use super::plan_side_chats::{
    beside_side_chat, plan_side_branch_pill, plan_side_chat_button, unmerged_bar,
};
use super::plan_steps::{build_plan_step_approve, build_plan_step_decision};
use super::ticket::ticket_context;
use crate::features::chats::{decision_chat, discuss_button};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, InspectorTab,
    Role, Selectable, TextAlign, TextStyle, ThemeMode, UiAction,
};
use roger_kit::{
    button_with_kbd, divider, label, paragraph, rich::MarkdownView, scroll_area, spacer,
    ButtonVariant,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{ArtifactCommand, OrchDecision};
use roger_state::logic::plan::plan_card::{format_revise_plan_label, PLAN_OTHER_OPTION_ID};
use roger_state::logic::threads::assignments::assigned_issue_key;
use roger_state::{AppState, DeckCard, PlanStage};

pub(super) fn build_plan_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let decision = card
        .decision_id
        .as_deref()
        .and_then(|id| ctx.state.decision_by_id(id));
    let stage = decision.map_or(PlanStage::Document, |d| ctx.state.plan_stage(d));
    let has_stepper = decision.is_some_and(|d| ctx.state.plan_has_stepper(d));
    let approve_step = decision
        .map_or(1, AppState::plan_step_count)
        .saturating_sub(1);
    let plan_step = if has_stepper {
        ctx.state.plan_step.min(approve_step)
    } else {
        0
    };
    let decision_id = card
        .decision_id
        .clone()
        .unwrap_or_else(|| card.id.clone());

    let asking = matches!(stage, PlanStage::Question { .. });
    if asking && ctx.state.decision_discuss_open {
        return base.child(decision_chat(ctx, &decision_id));
    }

    let stepper = has_stepper.then(|| {
        let sep = || {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().px(2.0).align(Align::Center).shrink(0.0))
                .child(Element::text(
                    "›",
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Regular,
                        line_height: 1.45,
                        color: tokens.border_medium,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
        };

        let mut crumbs = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .align(Align::Center)
                    .gap(4.0)
                    .min_w(0.0)
                    .shrink(1.0),
            )
            .child(plan_step_tab("plan-step-0", "Plan", 0, plan_step, ctx));
        for step in 1..approve_step {
            crumbs = crumbs.child(sep()).child(plan_step_tab(
                &format!("plan-step-{step}"),
                &format!("Decision {step}"),
                step,
                plan_step,
                ctx,
            ));
        }
        crumbs = crumbs.child(sep()).child(plan_step_tab(
            &format!("plan-step-{approve_step}"),
            "Approve",
            approve_step,
            plan_step,
            ctx,
        ));

        let mut stepper = Element::row(Role::TabList)
            .with_label("Plan steps")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(22.0, 0.0))
                    .align(Align::Center)
                    .gap(10.0)
                    .shrink(0.0),
            )
            .child(crumbs);
        if asking {
            let button = discuss_button(ctx, "plan-step-discuss", &decision_id);
            stepper = stepper.child(spacer()).child(button);
        } else if let Some(pill) = plan_side_branch_pill(ctx, &decision_id) {
            stepper = stepper.child(spacer()).child(pill);
        }
        stepper
    });

    let body = match stage {
        PlanStage::Document => build_plan_step_doc(ctx, card, decision),
        PlanStage::Question { .. } => build_plan_step_decision(ctx, card, decision),
        PlanStage::Approve => build_plan_step_approve(ctx, card, decision),
    };

    let note_placeholder = if has_stepper && stage == PlanStage::Approve {
        "Add build guidance, or send changes to revise the plan…"
    } else if matches!(stage, PlanStage::Question { .. }) {
        "Add a note or nuance for this decision… (optional)"
    } else {
        "Add a note or nuance for this plan… (optional)"
    };
    let note_id = card.decision_id.as_deref().unwrap_or(&card.id);
    let floating_note = match stage {
        PlanStage::Question { question, .. } => {
            let is_other = ctx
                .state
                .is_option_selected(note_id, &question.id, PLAN_OTHER_OPTION_ID);
            let step_placeholder = if is_other {
                "Write your custom answer for this decision…"
            } else {
                note_placeholder
            };
            floating_step_note(ctx, note_id, &question.id, step_placeholder)
        }
        _ => floating_note_dock(ctx, note_id, note_placeholder, "Send note"),
    };

    let artifact_count = ctx.state.artifacts_for_task(&card.task_id).len();
    let next_label = if plan_step + 1 == approve_step {
        "Review & Approve"
    } else if plan_step == 0 {
        "Start Decisions"
    } else {
        "Next decision"
    };
    let primary_cta = if !has_stepper || stage == PlanStage::Approve {
        button_with_kbd(
            "decision-approve",
            "Approve & Build",
            ButtonVariant::Primary,
            Some(IconKind::Check),
            None,
            Some("⌘1"),
            UiAction::ApproveDecision {
                decision_id: decision_id.clone(),
            },
            ctx.is_hovered("decision-approve"),
            ctx.is_focused("decision-approve"),
            tokens,
        )
    } else {
        button_with_kbd(
            "decision-next-step",
            next_label,
            ButtonVariant::Primary,
            None,
            Some(IconKind::ArrowRight),
            Some("⌘1"),
            UiAction::SetPlanStep(plan_step + 1),
            ctx.is_hovered("decision-next-step"),
            ctx.is_focused("decision-next-step"),
            tokens,
        )
    };

    let mut footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(button_with_kbd(
            "deck-dismiss",
            "Dismiss plan",
            ButtonVariant::Ghost,
            None,
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ));
    if has_stepper && plan_step > 0 {
        footer = footer.child(button_with_kbd(
            "plan-step-back",
            "Back",
            ButtonVariant::Ghost,
            Some(IconKind::ArrowLeft),
            None,
            None,
            UiAction::SetPlanStep(plan_step - 1),
            ctx.is_hovered("plan-step-back"),
            ctx.is_focused("plan-step-back"),
            tokens,
        ));
    }
    if artifact_count > 0 {
        footer = footer.child(button_with_kbd(
            "plan-artifacts",
            format!("Artifacts ({artifact_count})"),
            ButtonVariant::Ghost,
            Some(IconKind::Layers),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Artifacts,
            },
            ctx.is_hovered("plan-artifacts"),
            ctx.is_focused("plan-artifacts"),
            tokens,
        ));
    }
    let revise = UiAction::ReviseDecision {
        decision_id: card.decision_id.clone().unwrap_or_default(),
    };
    footer = footer.child(spacer());
    if has_stepper && stage == PlanStage::Document {
        if let Some((ref return_id, return_step)) = ctx.state.features.cards.return_to_decision_step
        {
            if return_id == &decision_id && return_step > 0 && return_step < approve_step {
                footer = footer.child(button_with_kbd(
                    "plan-return-to-decision",
                    format!("Return to Decision {return_step}"),
                    ButtonVariant::Ghost,
                    None,
                    Some(IconKind::ArrowRight),
                    None,
                    UiAction::SetPlanStep(return_step),
                    ctx.is_hovered("plan-return-to-decision"),
                    ctx.is_focused("plan-return-to-decision"),
                    tokens,
                ));
            }
        }
    }
    let queued_notes = decision.map_or(0, |d| ctx.state.queued_section_notes_count(d));
    if let Some(buttons) = hold_buttons(ctx, card, revise.clone()) {
        footer = footer.children(buttons);
    } else {
        if queued_notes > 0 {
            footer = footer.child(
                button_with_kbd(
                    "plan-revise-notes",
                    format_revise_plan_label(queued_notes),
                    ButtonVariant::Secondary,
                    Some(IconKind::MessageSquare),
                    None,
                    None,
                    revise,
                    ctx.is_hovered("plan-revise-notes"),
                    ctx.is_focused("plan-revise-notes"),
                    tokens,
                )
                .with_tooltip(
                    "Send notes & feedback to revise the plan read-only without starting code edits",
                ),
            );
        }
        footer = footer.child(primary_cta);
    }

    let side = plan_side_chat(ctx, card);
    let mut base = base
        .child(build_card_head(ctx, card, active_idx, total))
        .children(card_relations(ctx, card));
    if let Some(decision) = decision {
        if let Some(strip) = plan_reply_strip(ctx, decision) {
            base = base.child(divider(tokens)).child(strip);
        }
        let (pane, replaced) = plan_reply_pane(ctx, base, decision);
        if replaced {
            return pane;
        }
        base = pane;
    }
    if let Some(stepper) = stepper {
        base = base.child(divider(tokens)).child(stepper);
    }
    let above_plan = base.children.len();
    if side.is_none() {
        base = base.child(divider(tokens));
    }

    let artifacts = decision.and_then(|decision| {
        build_plan_artifact_stage(ctx, decision, &card.task_id, plan_step == 0)
    });
    let stage_content = if let Some(artifacts) = artifacts {
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_h(0.0)
                    .clip(),
            )
            .child(body)
            .child(artifacts)
    } else {
        body
    };
    let base = base.child(floating_note_layer(
        "plan-note-dock",
        stage_content,
        floating_note,
    ));
    let base = base.child(divider(tokens));
    let base = match decision.and_then(|decision| unmerged_bar(ctx, decision)) {
        Some(bar) => base.child(bar),
        None => base,
    };
    let base = base.child(footer);
    let Some(chat) = side else {
        return base;
    };
    let (_, right, canvas_w) = deck_insets(ctx, true);
    let width = deck_max_width(ctx, false, true).min(canvas_w - right * 2.0);
    beside_side_chat(ctx, base, above_plan, chat, width)
}

fn plan_step_tab(
    test_id: &str,
    text: &str,
    step: usize,
    current_step: usize,
    ctx: &RenderCtx<'_>,
) -> Element {
    let tokens = ctx.tokens;
    let active = current_step == step;
    let completed = current_step > step;
    let hovered = ctx.is_hovered(test_id);
    let fg = if active {
        tokens.text_strong
    } else if hovered {
        tokens.text_primary
    } else if completed {
        tokens.text_secondary
    } else {
        tokens.text_muted
    };
    let weight = if active {
        FontWeight::SemiBold
    } else {
        FontWeight::Medium
    };

    let underline = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w_full().h(1.5).shrink(0.0))
        .with_background(if active {
            tokens.accent_color
        } else {
            Color::TRANSPARENT
        });

    let mut label_row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0));
    if completed {
        label_row = label_row.child(Element::icon(IconKind::Check, tokens.success, 11.0));
    }
    label_row = label_row.child(Element::text(
        text,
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

    Element::column(Role::Tab)
        .with_test_id(test_id)
        .with_label(text)
        .with_selected(active)
        .with_action(UiAction::SetPlanStep(step))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::column()
                .padding(Edges::new(9.0, 6.0, 0.0, 6.0))
                .gap(7.5)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label_row)
        .child(underline)
}

fn build_plan_step_doc(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    decision: Option<&OrchDecision>,
) -> Element {
    let tokens = ctx.tokens;
    let ticket = short_ticket_label(ctx.state, card);
    let ticket_title = if ticket == "FRUIT-5" {
        "Gift wrapping option".to_string()
    } else {
        ctx.state
            .task_by_id(&card.task_id)
            .map(|t| t.title.clone())
            .unwrap_or_else(|| card.title.clone())
    };

    let title_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(make_selectable(
            Element::text(
                card.title.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 17.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.32,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_letter_spacing_em(-0.018)
            .with_selectable(Selectable {
                key: format!("plan-title:{}", card.id),
                brk: BlockBreak::Paragraph,
                ..Selectable::default()
            })
            .with_role(Role::Heading),
            format!("plan-title-{}", card.id),
        ))
        .child(spacer())
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().align(Align::Center).gap(4.0).shrink(0.0))
                .children(plan_side_chat_button(ctx, card))
                .children(plan_edit_button(ctx, card))
                .child(
                    Element::row(Role::Button)
                        .with_test_id("plan-full-screen")
                        .with_label("Full screen")
                        .with_action(UiAction::OpenInspector {
                            task_id: card.task_id.clone(),
                            tab: InspectorTab::Artifacts,
                        })
                        .with_focusable(true)
                        .with_cursor(CursorKind::Pointer)
                        .with_style(
                            LayoutStyle::row()
                                .align(Align::Center)
                                .gap(4.0)
                                .px(6.0)
                                .py(3.0)
                                .shrink(0.0),
                        )
                        .with_radius(6.0)
                        .with_background(if ctx.is_hovered("plan-full-screen") {
                            tokens.bg_surface_hover
                        } else {
                            Color::TRANSPARENT
                        })
                        .child(label(
                            "Full screen",
                            11.0,
                            FontWeight::Medium,
                            if ctx.is_hovered("plan-full-screen") {
                                tokens.text_strong
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(Element::icon(
                            IconKind::ArrowUpRight,
                            if ctx.is_hovered("plan-full-screen") {
                                tokens.text_strong
                            } else {
                                tokens.text_muted
                            },
                            12.0,
                        )),
                ),
        );

    let issue = ctx
        .state
        .task_by_id(&card.task_id)
        .and_then(assigned_issue_key);

    let ticket_top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center).gap(7.0))
        .child(label(ticket, 11.0, FontWeight::SemiBold, tokens.accent_text))
        .child(label(
            ticket_title,
            12.0,
            FontWeight::Medium,
            tokens.text_primary,
        ));

    let ticket_desc = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full())
        .child(paragraph(
            &card.summary,
            12.0,
            tokens.text_secondary,
            1.45,
        ));

    let subtle_tint = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.02),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.025),
    };
    let linear_box = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(12.0, 9.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .with_background(subtle_tint)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(ticket_top)
        .child(ticket_desc);

    let decision_id = card.decision_id.as_deref().unwrap_or_default();
    let spec = ctx.state.plan_artifact(decision_id, &card.task_id);
    let spec_content = spec.and_then(|artifact| ctx.state.artifact_text(&artifact.id));
    let spec_request = spec.map(|artifact| ArtifactCommand::Content {
        artifact_id: artifact.id.clone(),
    });

    let mut top = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(title_row);
    if ctx.state.connection.is_demo() {
        top = top.child(linear_box);
    } else if let Some(context) =
        issue.and_then(|key| ticket_context(ctx, card.decision_id.as_deref()?, key))
    {
        top = top.child(context);
    }
    let summary_text = ctx
        .state
        .decision_by_id(decision_id)
        .map(|decision| decision.summary.as_str())
        .filter(|summary| !summary.trim().is_empty());
    if let Some(summary) = summary_text.filter(|_| !ctx.state.connection.is_demo()) {
        let key = format!("plan-doc-summary-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
        let doc_task = card.task_id.clone();
        let events = move |event| {
            Some(
                roger_core::DocumentsAction::Event {
                    document: doc_key.clone(),
                    task_id: Some(doc_task.clone()),
                    event,
                }
                .into(),
            )
        };
        let marks = crate::features::status_chips::status_marks(ctx);
        let markdown = MarkdownView {
            options: crate::features::status_chips::md_options(ctx),
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        top = top.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(markdown.view(summary, tokens)),
        );
    }

    let mut body = scroll_area(ctx.ui, "plan-document", tokens)
        .with_label("Plan")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(20.0, 22.0, FLOATING_NOTE_CLEARANCE, 22.0))
                .gap(16.0)
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .children(catch_up_block(ctx, card))
        .child(top);

    if let Some(editor) = plan_editor(ctx, card) {
        return body.child(editor);
    }

    if card.task_id == "otask_fruit_5" {
        let active_underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(tokens.accent_color);
        let clear_underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(Color::TRANSPARENT);

        let sec_tab_basket = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(4.0, 2.0, 0.0, 2.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label("Basket", 12.0, FontWeight::SemiBold, tokens.text_strong))
            .child(active_underline);

        let sec_tab_price = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(4.0, 2.0, 0.0, 2.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().align(Align::Center).gap(5.0).shrink(0.0))
                    .child(label("Price", 12.0, FontWeight::Medium, tokens.text_muted))
                    .child(label("D1", 10.0, FontWeight::SemiBold, tokens.text_muted)),
            )
            .child(clear_underline.clone());

        let sec_tab_checks = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(4.0, 2.0, 0.0, 2.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label("Checks", 12.0, FontWeight::Medium, tokens.text_muted))
            .child(clear_underline);

        let walkthrough_tabs = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .gap(16.0)
                    .shrink(0.0),
            )
            .child(sec_tab_basket)
            .child(sec_tab_price)
            .child(sec_tab_checks)
            .child(spacer())
            .child(label(
                "All sections",
                11.5,
                FontWeight::Medium,
                tokens.text_muted,
            ));

        let section_content = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(4.0, 0.0, 12.0, 0.0))
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(label("Basket", 14.0, FontWeight::SemiBold, tokens.text_strong))
            .child(paragraph(
                "A \"Wrap it as a gift\" tick box above the totals.",
                13.5,
                tokens.text_primary,
                1.45,
            ));

        let pagination_row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::new(8.0, 0.0, 0.0, 0.0))
                    .align(Align::Center)
                    .justify(Justify::SpaceBetween)
                    .shrink(0.0),
            )
            .child(label(
                "← Previous",
                11.5,
                FontWeight::Medium,
                tokens.text_muted.with_alpha(0.45),
            ))
            .child(Element::text(
                "1 / 3",
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.3,
                    color: tokens.text_muted,
                    align: TextAlign::Center,
                    wrap: false,
                },
            ))
            .child(label(
                "Next: Price →",
                11.5,
                FontWeight::Medium,
                tokens.text_secondary,
            ));

        body = body
            .child(paragraph(
                "A tick box in the basket, priced in the basket rules and tested there.",
                13.5,
                tokens.text_primary,
                1.45,
            ))
            .child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().shrink(0.0))
                    .child(walkthrough_tabs)
                    .child(divider(tokens)),
            )
            .child(section_content)
            .child(divider(tokens))
            .child(pagination_row);
    } else if let Some(sections) = plan_sections(ctx, decision_id, &card.task_id) {
        body = body.child(sections);
    } else if let Some(md) = spec_content {
        let key = format!("plan-spec-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
        let doc_task = card.task_id.clone();
        let events = move |event| {
            Some(
                roger_core::DocumentsAction::Event {
                    document: doc_key.clone(),
                    task_id: Some(doc_task.clone()),
                    event,
                }
                .into(),
            )
        };
        let markdown = MarkdownView {
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        body = body.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(markdown.view(md, tokens)),
        );
    } else if let Some(error) = spec_request
        .clone()
        .and_then(|request| ctx.state.load_error(request))
    {
        body = body.child(paragraph(error, 12.0, tokens.danger, 1.45));
    } else if spec_request.is_some_and(|request| ctx.state.is_loading(request)) {
        body = body.child(paragraph("Loading the plan…", 12.0, tokens.text_muted, 1.45));
    } else if !ctx.state.connection.is_demo() {
        let summary = ctx
            .state
            .decision_by_id(decision_id)
            .map(|decision| decision.summary.as_str())
            .filter(|summary| !summary.trim().is_empty())
            .unwrap_or(card.summary.as_str());
        let key = format!("plan-summary-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
        let doc_task = card.task_id.clone();
        let events = move |event| {
            Some(
                roger_core::DocumentsAction::Event {
                    document: doc_key.clone(),
                    task_id: Some(doc_task.clone()),
                    event,
                }
                .into(),
            )
        };
        let marks = crate::features::status_chips::status_marks(ctx);
        let markdown = MarkdownView {
            options: crate::features::status_chips::md_options(ctx),
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        body = body.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().shrink(0.0))
                .child(markdown.view(summary, tokens)),
        );
    }

    if let Some(dec) = decision.filter(|d| !ctx.state.plan_has_stepper(d)) {
        if let Some(row) = plan_build_model_row(ctx, dec, false) {
            body = body.child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(0.0, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(row),
            );
        }
    }

    body
}

pub(super) fn plan_build_model_row(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    top_gap: bool,
) -> Option<Element> {
    let offer = ctx.state.plan_build_model_offer(decision)?;
    let tokens = ctx.tokens;
    let switch_id = "plan-build-model-switch";
    let copy = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(2.0),
        )
        .child(Element::text(
            offer.title.clone(),
            TextStyle {
                font: FontKind::Sans,
                size: 12.0,
                weight: FontWeight::Medium,
                line_height: 1.35,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: true,
            },
        ))
        .child(Element::text(
            offer.description,
            TextStyle {
                font: FontKind::Sans,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.4,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: true,
            },
        ));
    let switch = Element::row(Role::Switch)
        .with_test_id(switch_id)
        .with_label(offer.title)
        .with_style(LayoutStyle::row().shrink(0.0))
        .with_radius(8.0)
        .with_action(
            roger_core::CardsAction::SetBuildModel {
                decision_id: decision.id.clone(),
                enabled: !offer.checked,
            }
            .into(),
        )
        .with_focusable(true)
        .with_checked(Some(offer.checked))
        .with_cursor(CursorKind::Pointer)
        .child(crate::features::settings::widgets::switch_sm_animated(
            ctx.ui,
            switch_id,
            offer.checked,
            tokens,
        ));
    let mut row = Element::row(Role::Region)
        .with_test_id("plan-build-model-row")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(14.0)
                .shrink(0.0),
        )
        .child(copy)
        .child(switch);
    if offer.checked {
        row = row.with_background(tokens.bg_surface_hover);
    }
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::new(if top_gap { 16.0 } else { 0.0 }, 0.0, 0.0, 0.0))
                    .shrink(0.0),
            )
            .child(divider(tokens))
            .child(row)
            .child(divider(tokens)),
    )
}
