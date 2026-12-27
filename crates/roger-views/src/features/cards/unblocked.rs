use super::shell::{prose, CardButton};
use crate::main_view::RenderCtx;
use roger_core::{CardsAction, Edges, FontWeight, Role};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{DecisionCommand, OrchTask, ResolveDecisionBody};
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::logic::threads::thread_blocking::{format_blocker_outcomes, is_thread_unblocked};
use roger_state::{DeckCard, DeckCardKind};

pub fn unblocked_strip(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    let plan = match card.kind {
        DeckCardKind::Plan => card.decision_id.as_deref(),
        DeckCardKind::Decision | DeckCardKind::Review | DeckCardKind::Audit => None,
        _ => return None,
    };
    let task: &OrchTask = ctx
        .state
        .task_by_id(&card.task_id)
        .filter(|task| is_thread_unblocked(task))?;
    let tokens = ctx.tokens;

    let outcomes = format_blocker_outcomes(&task.blocked_by);
    let summary_text = format!("Unblocked. {outcomes}");
    let base_style = roger_core::TextStyle {
        font: roger_core::FontKind::Sans,
        size: 12.0,
        weight: FontWeight::Regular,
        line_height: 1.4,
        color: tokens.text_primary,
        align: roger_core::TextAlign::Left,
        wrap: true,
    };
    let mut bold_prefix = roger_core::TextSpan::new("Unblocked.", &base_style);
    bold_prefix.weight = FontWeight::SemiBold;
    bold_prefix.color = tokens.text_strong;
    let mut copy = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(3.0),
        )
        .child(
            Element::rich_text(roger_core::RichText::new(
                &base_style,
                vec![
                    bold_prefix,
                    roger_core::TextSpan::new(format!(" {outcomes}"), &base_style),
                ],
            ))
            .with_tooltip(summary_text),
        );
    let note = strip_status_refs(task.block_note.as_deref().unwrap_or_default());
    if !note.is_empty() {
        let note_text = format!("Your note goes to the agent with its next message: “{note}”");
        copy = copy.child(
            prose(note_text.clone(), 11.5, FontWeight::Regular, tokens.text_muted)
                .with_tooltip(note_text),
        );
    }
    if plan.is_some() {
        copy = copy.child(prose(
            "This plan was written before that.",
            11.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }

    let mut strip = Element::row(Role::Region)
        .with_label("Unblocked")
        .with_test_id("unblocked-strip")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 9.0))
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_composer)
        .child(copy);
    if let Some(decision_id) = plan {
        let updating = ctx.state.is_loading(DecisionCommand::Resolve {
            decision_id: decision_id.to_string(),
            body: ResolveDecisionBody::default(),
        });
        strip = strip.child(
            CardButton::new(
                "unblocked-update-plan",
                "Update plan",
                CardsAction::UpdatePlan(decision_id.to_string()),
            )
            .enabled(!updating)
            .build(ctx),
        );
    }
    Some(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(strip)
            .child(roger_kit::divider(tokens)),
    )
}
