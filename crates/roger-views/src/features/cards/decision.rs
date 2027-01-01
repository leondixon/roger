use super::artifacts::build_decision_artifact_stage;
use super::catch_up::catch_up_block_padded;
use super::deck::{build_card_head, card_relations};
use super::hold::hold_buttons;
use super::note::{flat_decision_note_dock, flat_note_dock_layer, make_selectable};
use super::routing::routing_row;
use super::shell::{close_question, dismiss_action, key_hint};
use crate::features::chats::{decision_chat, discuss_button};
use crate::main_view::RenderCtx;
use roger_core::{
    CardsAction, Edges, FontKind, FontWeight, IconKind, InspectorTab, Role, TextAlign, TextStyle,
    UiAction,
};
use roger_kit::{
    button_with_kbd, divider, flat_radio_option, label, rich::MarkdownView, scroll_area,
    scroll_scope, split_wrapping_row, wrapping_row, ButtonVariant,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchDecision, OrchTask, SAFEGUARD_REWRITE_OPTION_ID};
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

    let task = ctx.state.task_by_id(&card.task_id);
    let safeguard_blocked = decision.is_some_and(OrchDecision::is_safeguard_block)
        || task.is_some_and(OrchTask::is_safeguard_blocked);
    let discuss_btn = discuss_button(ctx, "decision-discuss", &decision_id);

    let eyebrow_label = if picks_version {
        label("Two Macs", 11.0, FontWeight::SemiBold, tokens.warning)
            .with_letter_spacing_em(0.02)
    } else if safeguard_blocked {
        let mut badge = Element::row(Role::Badge)
            .with_test_id("decision-safeguard-badge")
            .with_label("Blocked by safeguards")
            .with_style(LayoutStyle::row().gap(5.0).align(Align::Center).shrink(0.0))
            .child(Element::icon(IconKind::ShieldAlert, tokens.warning, 12.0))
            .child(
                label(
                    "Blocked by safeguards",
                    11.0,
                    FontWeight::SemiBold,
                    tokens.warning,
                )
                .with_letter_spacing_em(0.02),
            );
        if let Some(tip) = task.and_then(|task| ctx.state.safeguard_block_tooltip(task)) {
            badge = badge.with_tooltip(tip);
        }
        badge
    } else {
        label(
            "Mid-flight decision",
            11.0,
            FontWeight::SemiBold,
            tokens.warning,
        )
        .with_letter_spacing_em(0.02)
    };

    let eyebrow_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(eyebrow_label)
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
        let question_key = match asked {
            Some(question) => format!("decision-question-{decision_id}-{}", question.id),
            None => format!("decision-question-{decision_id}"),
        };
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
            .child(decision_markdown(
                ctx,
                question_key,
                &card.task_id,
                question_text,
                13.5,
                1.55,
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
        top_body = top_body.child(decision_markdown(
            ctx,
            format!("decision-summary-{decision_id}"),
            &card.task_id,
            summary_src,
            14.0,
            1.62,
        ));
    }

    let radio_list = decision.map_or_else(
        || Element::column(Role::List).with_label("Decision options"),
        |dec| {
            let list = decision_option_list_with(
                ctx,
                dec,
                "Decision options",
                !dec.is_safeguard_block(),
            );
            if picks_version {
                list.child(divider(tokens))
            } else {
                list
            }
        },
    );

    let later_questions =
        decision.is_some_and(|d| ctx.state.plan_step + 1 < d.questions.len());
    let note_id = card.decision_id.as_deref().unwrap_or(&card.id);
    let draft = roger_state::features::cards::decision_draft_key(note_id);
    let is_other = decision.is_some_and(|d| {
        let qid = ctx.state.current_question_id(d);
        ctx.state.is_option_selected(&d.id, qid, PLAN_OTHER_OPTION_ID)
    });
    let is_rewrite = decision.is_some_and(|d| {
        let qid = ctx.state.current_question_id(d);
        ctx.state
            .is_option_selected(&d.id, qid, SAFEGUARD_REWRITE_OPTION_ID)
    });
    let note_placeholder = if is_rewrite {
        "Write the replacement request…"
    } else if is_other {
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
        let dec_note = flat_decision_note_dock(ctx, note_id, note_placeholder, "Send decision");
        flat_note_dock_layer("decision-note-dock", dec_body, None, dec_note)
    };

    let artifact_count = ctx
        .state
        .artifacts
        .iter()
        .filter(|a| a.task_id == card.task_id)
        .count();
    let mut footer_left = wrapping_row(8.0).child(button_with_kbd(
        "deck-dismiss",
        "Dismiss",
        ButtonVariant::Ghost,
        None,
        None,
        key_hint(ctx, Some("⌘2")),
        dismiss_action(ctx, &card.id),
        ctx.is_hovered("deck-dismiss"),
        ctx.is_focused("deck-dismiss"),
        tokens,
    ));
    if artifact_count > 0 {
        footer_left = footer_left.child(button_with_kbd(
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
    let selected_has_terminal = decision.is_some_and(|dec| {
        let answers = ctx.state.answers(&dec.id);
        let qid = ctx.state.current_question_id(dec);
        let current_selected = answers
            .get(qid)
            .filter(|a| !a.option_id.is_empty() && !a.is_custom())
            .and_then(|a| {
                let options = dec
                    .questions
                    .iter()
                    .find(|q| q.id == qid)
                    .map_or(&dec.options, |q| &q.options);
                options.iter().find(|opt| opt.id == a.option_id)
            });
        current_selected.is_some_and(|opt| opt.terminal_action().is_some())
            || dec.questions.iter().any(|q| {
                answers
                    .get(&q.id)
                    .filter(|a| !a.option_id.is_empty() && !a.is_custom())
                    .and_then(|a| q.options.iter().find(|opt| opt.id == a.option_id))
                    .is_some_and(|opt| opt.terminal_action().is_some())
            })
    });
    let routing = decision
        .filter(|_| !later_questions)
        .and_then(|d| Some((d, ctx.state.card_routing(d)?)));
    let switch_name = routing
        .as_ref()
        .and_then(|(_, offer)| offer.switch_name.as_deref());
    let primary_label = match switch_name {
        _ if later_questions => "Next question".to_string(),
        Some(name) if selected_has_terminal => format!("Open terminal & switch to {name}"),
        Some(name) => format!("Confirm & switch to {name}"),
        None if selected_has_terminal => "Confirm & open terminal".to_string(),
        None if has_selection => "Confirm choice".to_string(),
        None => "Send decision".to_string(),
    };
    let can_submit = later_questions
        || if is_rewrite {
            has_note
        } else {
            has_selection || has_note
        };
    let mut primary = button_with_kbd(
        "decision-approve",
        primary_label,
        ButtonVariant::Primary,
        None,
        None,
        key_hint(ctx, Some("⌘1")),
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
    let mut footer = split_wrapping_row(8.0)
        .child(footer_left)
        .child(
            wrapping_row(8.0)
                .children(hold_buttons(ctx, card, send).unwrap_or_else(|| vec![primary])),
        );
    footer.style = footer.style.padding(Edges::xy(22.0, 11.0)).shrink(0.0);
    let question = close_question(
        ctx,
        &card.id,
        "The thread is cancelled and its work stops. This can't be undone. It stays under Failed / Cancelled.",
    );
    let routing = routing.filter(|_| question.is_none());

    base.child(build_card_head(ctx, card, active_idx, total))
        .children(card_relations(ctx, card))
        .child(divider(tokens))
        .child(dec_stage)
        .child(divider(tokens))
        .children(routing.map(|(decision, offer)| routing_row(ctx, decision, offer)))
        .child(question.unwrap_or(footer))
}

fn decision_markdown(
    ctx: &RenderCtx<'_>,
    key: String,
    task_id: &str,
    text: &str,
    size: f32,
    line_height: f32,
) -> Element {
    let view = ctx.state.features.documents.view(&key);
    let doc_key = key.clone();
    let doc_task = task_id.to_string();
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
    let worker = super::run_block::worker(ctx, Some(task_id));
    let md = MarkdownView {
        run: super::run_block::options(ctx, worker.as_ref()),
        options: crate::features::status_chips::md_options(ctx),
        size,
        line_height,
        statuses: Some(&marks),
        events: Some(&events),
        state: Some(&view),
        ..MarkdownView::new(&key)
    };
    md.view(text, ctx.tokens)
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
        let tag_below = opt.recommended && ctx.is_compact();
        let mut row = flat_radio_option(
            &opt_id,
            &opt.label,
            opt.description.as_deref(),
            opt.recommended && !tag_below,
            selected(&opt.id),
            UiAction::SelectDecisionOption {
                decision_id: dec.id.clone(),
                option_id: opt.id.clone(),
            },
            ctx.is_hovered(&opt_id),
            tokens,
        );
        if let Some(body) = row.children.last_mut().filter(|_| tag_below) {
            body.children.insert(
                1,
                label("Recommended", 10.0, FontWeight::SemiBold, tokens.accent_text)
                    .with_letter_spacing_em(0.02),
            );
        }
        if opt.terminal_action().is_some() {
            let term_btn_id = format!("option-terminal-{}-{}", dec.id, opt.id);
            row = row.child(roger_kit::button(
                &term_btn_id,
                "Open terminal",
                ButtonVariant::Secondary,
                Some(IconKind::Terminal),
                UiAction::from(CardsAction::OpenDecisionOptionTerminal {
                    decision_id: dec.id.clone(),
                    option_id: opt.id.clone(),
                }),
                ctx.is_hovered(&term_btn_id),
                ctx.is_focused(&term_btn_id),
                tokens,
            ));
        }
        list = list.child(row);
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
