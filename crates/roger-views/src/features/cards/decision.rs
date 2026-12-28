use super::artifacts::build_decision_artifact_stage;
use super::catch_up::catch_up_block_padded;
use super::deck::{build_card_head, card_relations};
use super::hold::hold_buttons;
use super::note::{
    floating_note_dock, floating_note_layer, make_selectable, FLOATING_NOTE_CLEARANCE,
};
use crate::features::chats::{decision_chat, discuss_button};
use crate::main_view::RenderCtx;
use roger_core::{
    CardsAction, Edges, FontKind, FontWeight, IconKind, InspectorTab, Role, TextAlign, TextStyle,
    UiAction,
};
use roger_kit::{
    button_with_kbd, divider, flat_radio_option, label, rich::MarkdownView, scroll_area,
    scroll_scope, spacer, ButtonVariant,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::OrchDecision;
use roger_state::logic::plan::plan_card::PLAN_OTHER_OPTION_ID;
use roger_state::DeckCard;

pub(super) fn build_decision_card(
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
    let decision_id = card
        .decision_id
        .clone()
        .unwrap_or_else(|| card.id.clone());

    let asked = decision.and_then(|d| {
        let id = ctx.state.current_question_id(d);
        d.questions.iter().find(|question| question.id == id)
    });
    let question_text = asked
        .map(|question| question.prompt.as_str())
        .or_else(|| decision.map(|d| d.question.as_str()))
        .filter(|s| !s.is_empty())
        .unwrap_or(card.subtitle.as_str());

    let picks_version = decision.is_some_and(OrchDecision::is_version_choice);
    if ctx.state.decision_discuss_open && !picks_version {
        return base.child(decision_chat(ctx, &decision_id));
    }

    let discuss_btn = discuss_button(ctx, "decision-discuss", &decision_id);

    let eyebrow_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(
            label(
                if picks_version { "Two Macs" } else { "Mid-flight decision" },
                11.0, FontWeight::SemiBold,
                tokens.warning,
            )
            .with_letter_spacing_em(0.02),
        )
        .children((!picks_version).then_some(discuss_btn));

    let title_text = decision
        .map(|d| d.title.as_str())
        .filter(|s| !s.trim().is_empty());
    let mut top_body = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(20.0, 22.0, 16.0, 22.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .child(eyebrow_row);
    if let Some(title) = title_text.filter(|t| t.trim() != question_text.trim()) {
        top_body = top_body
            .child(make_selectable(
                Element::text(
                    title,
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
                .with_role(Role::Heading),
                format!("decision-title-{decision_id}"),
            ))
            .child(make_selectable(
                crate::features::status_chips::status_linked_text(
                    ctx,
                    &card.task_id,
                    question_text,
                    TextStyle {
                        font: FontKind::Sans,
                        size: 13.5,
                        weight: FontWeight::Regular,
                        line_height: 1.55,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                    false,
                ),
                format!("decision-question-{decision_id}"),
            ));
    } else {
        top_body = top_body.child(make_selectable(
            Element::text(
                title_text.unwrap_or(question_text),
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
            .with_role(Role::Heading),
            format!("decision-title-{decision_id}"),
        ));
    }

    let summary_src = decision
        .map(|d| d.summary.as_str())
        .filter(|s| !s.is_empty() && s.trim() != question_text.trim())
        .unwrap_or(card.summary.as_str());
    if !summary_src.trim().is_empty() && summary_src.trim() != question_text.trim() {
        let key = format!("decision-summary-{decision_id}");
        let view = ctx.state.features.documents.view(&key);
        let doc_key = key.clone();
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
        let marks = crate::features::status_chips::status_marks(ctx);
        let summary = MarkdownView {
            options: crate::features::status_chips::md_options(ctx),
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            ..MarkdownView::new(&key)
        };
        top_body = top_body.child(summary.view(summary_src, tokens));
    }

    let radio_list = decision.map_or_else(
        || Element::column(Role::List).with_label("Decision options"),
        |dec| decision_option_list(ctx, dec, "Decision options").child(divider(tokens)),
    );

    let later_questions =
        decision.is_some_and(|d| ctx.state.plan_step + 1 < d.questions.len());
    let note_id = card.decision_id.as_deref().unwrap_or(&card.id);
    let draft = roger_state::features::cards::decision_draft_key(note_id);
    let is_other = decision.is_some_and(|d| {
        let qid = ctx.state.current_question_id(d);
        ctx.state.is_option_selected(&d.id, qid, PLAN_OTHER_OPTION_ID)
    });
    let note_placeholder = if is_other {
        "Write your custom answer for this decision…"
    } else {
        "Add a note or nuance for this decision… (optional)"
    };
    let dec_body = scroll_scope(
        scroll_area(ctx.ui, "decision-card-body", tokens),
        ctx.ui,
        format!("{}:{}", card.id, ctx.state.plan_step),
    )
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(
                    0.0,
                    0.0,
                    if picks_version {
                        0.0
                    } else {
                        FLOATING_NOTE_CLEARANCE
                    },
                    0.0,
                ))
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .children(catch_up_block_padded(ctx, card))
        .child(top_body)
        .children(decision.and_then(|decision| build_decision_artifact_stage(ctx, decision)))
        .child(radio_list);
    let dec_stage = if picks_version {
        dec_body
    } else {
        let dec_note = floating_note_dock(ctx, note_id, note_placeholder, "Send decision");
        floating_note_layer("decision-note-dock", dec_body, dec_note)
    };

    let artifact_count = ctx
        .state
        .artifacts
        .iter()
        .filter(|a| a.task_id == card.task_id)
        .count();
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
            "Dismiss",
            ButtonVariant::Ghost,
            None,
            None,
            Some("⌘2"),
            UiAction::DismissDeckCard(card.id.clone()),
            ctx.is_hovered("deck-dismiss"),
            ctx.is_focused("deck-dismiss"),
            tokens,
        ));
    if artifact_count > 0 {
        footer = footer.child(button_with_kbd(
            "decision-artifacts",
            format!("Artifacts ({artifact_count})"),
            ButtonVariant::Ghost,
            Some(IconKind::Layers),
            None,
            None,
            UiAction::OpenInspector {
                task_id: card.task_id.clone(),
                tab: InspectorTab::Artifacts,
            },
            ctx.is_hovered("decision-artifacts"),
            ctx.is_focused("decision-artifacts"),
            tokens,
        ));
    }
    let footer = footer.child(spacer());
    let send = UiAction::ApproveDecision {
        decision_id: card.decision_id.clone().unwrap_or_default(),
    };
    let has_selection = decision.is_some_and(|dec| {
        let answers = ctx.state.answers(&dec.id);
        let qid = ctx.state.current_question_id(dec);
        answers
            .get(qid)
            .is_some_and(|a| !a.option_id.is_empty() && !a.is_custom())
    });
    let has_note = !ctx.state.decision_note(note_id).trim().is_empty()
        || ctx
            .state
            .features
            .composer
            .extras
            .get(&draft)
            .is_some_and(|e| *e != Default::default());
    let primary_label = if later_questions {
        "Next question"
    } else if has_selection {
        "Confirm choice"
    } else {
        "Send decision"
    };
    let can_submit = later_questions || has_selection || has_note;
    let mut primary = button_with_kbd(
        "decision-approve",
        primary_label,
        ButtonVariant::Primary,
        None,
        None,
        Some("⌘1"),
        if later_questions {
            UiAction::SetPlanStep(ctx.state.plan_step + 1)
        } else {
            UiAction::ApproveDecision { decision_id }
        },
        ctx.is_hovered("decision-approve"),
        ctx.is_focused("decision-approve"),
        tokens,
    );
    if !can_submit {
        primary = primary.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }
    let footer = footer.children(hold_buttons(ctx, card, send).unwrap_or_else(|| vec![primary]));

    base.child(build_card_head(ctx, card, active_idx, total))
        .children(card_relations(ctx, card))
        .child(divider(tokens))
        .child(dec_stage)
        .child(divider(tokens))
        .child(footer)
}

fn decision_option_list(ctx: &RenderCtx<'_>, dec: &OrchDecision, name: &str) -> Element {
    decision_option_list_with(ctx, dec, name, true)
}

pub(super) fn decision_option_list_with(
    ctx: &RenderCtx<'_>,
    dec: &OrchDecision,
    name: &str,
    allow_custom_opt: bool,
) -> Element {
    let tokens = ctx.tokens;
    let question_id = ctx.state.current_question_id(dec);
    let question = dec.questions.iter().find(|q| q.id == question_id);
    let options = question.map_or(&dec.options, |question| &question.options);
    let allow_custom = allow_custom_opt && question.is_none_or(|question| question.allow_custom);
    let selected =
        |option_id: &str| ctx.state.is_option_selected(&dec.id, question_id, option_id);

    let mut list = Element::column(Role::List)
        .with_label(name)
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip())
        .child(divider(tokens));
    for (i, opt) in options.iter().enumerate() {
        if i > 0 {
            list = list.child(divider(tokens));
        }
        let opt_id = format!("option-{}-{}", dec.id, opt.id);
        list = list.child(flat_radio_option(
            &opt_id,
            &opt.label,
            opt.description.as_deref(),
            opt.recommended,
            selected(&opt.id),
            UiAction::SelectDecisionOption {
                decision_id: dec.id.clone(),
                option_id: opt.id.clone(),
            },
            ctx.is_hovered(&opt_id),
            tokens,
        ));
    }
    if !allow_custom {
        return list;
    }
    if !options.is_empty() {
        list = list.child(divider(tokens));
    }
    let other_id = format!("option-{}-other", dec.id);
    let writing = selected(PLAN_OTHER_OPTION_ID);
    list.child(flat_radio_option(
        &other_id,
        "Something else",
        Some("Write custom direction for this decision below."),
        false,
        writing,
        UiAction::from(CardsAction::PickOption {
            decision_id: dec.id.clone(),
            question_id: question_id.to_string(),
            option_id: None,
        }),
        ctx.is_hovered(&other_id),
        tokens,
    ))
}
