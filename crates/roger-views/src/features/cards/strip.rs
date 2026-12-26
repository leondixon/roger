use crate::main_view::{card_dot_color, RenderCtx};
use roger_core::{Border, CardsAction, CursorKind, FontWeight, Role, ScrollAxis, Shadow};
use roger_kit::{label, scroll_area, scroll_axis};
use roger_layout::{Align, Element, LayoutStyle};
use roger_state::DeckCard;
use roger_state::logic::threads::assignments::{
    secondary_ticket_id, thread_display_title, thread_label, thread_ticket_id,
};
use roger_state::AppState;

pub(crate) struct CardNames {
    pub tab: String,
    pub name: String,
    pub tooltip: String,
}

fn asking_subthread<'a>(state: &'a AppState, card: &DeckCard) -> Option<&'a str> {
    card.ask.as_ref()?;
    state.task_by_id(&card.task_id).map(|task| task.title.as_str())
}

pub(crate) fn card_names(state: &AppState, card: &DeckCard) -> CardNames {
    let kind = card.kind.label();
    let Some(task) = state.card_thread(card) else {
        return CardNames {
            tab: kind.to_string(),
            name: format!("Open {kind}: {}", card.title),
            tooltip: format!("{}\n{kind}", card.title),
        };
    };
    let prefixes = state
        .projects
        .iter()
        .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
        .collect();
    let tab = thread_ticket_id(task, &prefixes).unwrap_or_else(|| kind.to_string());
    let mut meta = vec![kind.to_string()];
    meta.extend(secondary_ticket_id(task, &prefixes));
    if let Some(name) = asking_subthread(state, card) {
        meta.push(format!("from {name}"));
    }
    let meta = meta.join(" · ");
    CardNames {
        tab,
        name: format!("Open {} — {meta}", thread_label(task, &prefixes)),
        tooltip: format!("{}\n{meta}", thread_display_title(task, &prefixes)),
    }
}

fn pill(ctx: &RenderCtx<'_>, test_id: &str, text: String, dot: roger_core::Color) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let pill = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::row()
                .h(34.0)
                .px(13.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(8.0)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w(8.0).h(8.0).shrink(0.0))
                .with_background(dot)
                .with_radius(4.0),
        )
        .child(label(
            text,
            13.0,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ));
    if hovered {
        pill.with_background(tokens.bg_surface_hover)
    } else {
        pill
    }
}

pub(crate) fn build_card_strip(ctx: &RenderCtx<'_>, cards: &[DeckCard], quiet: bool) -> Element {
    let tokens = ctx.tokens;
    let strip = scroll_area(ctx.ui, "orbit-card-strip", tokens);
    let mut strip = scroll_axis(strip, ScrollAxis::Horizontal)
        .with_label("Cards waiting for you")
        .with_style(
            LayoutStyle::row()
                .p(4.0)
                .gap(4.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(1.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 6.0,
            blur: 18.0,
            spread: 0.0,
            color: tokens.shadow_pill,
        });
    if quiet {
        let count = cards.len();
        let needs = if count == 1 { "needs" } else { "need" };
        return strip.child(
            pill(
                ctx,
                "orbit-card-0",
                format!("{count} {needs} you"),
                tokens.warning,
            )
            .with_label(format!("{count} {needs} you"))
            .with_tooltip("Open the first card")
            .with_action(CardsAction::OpenDeckCard(0).into()),
        );
    }
    for (index, card) in cards.iter().enumerate() {
        let names = card_names(ctx.state, card);
        strip = strip.child(
            pill(
                ctx,
                &format!("orbit-card-{index}"),
                names.tab,
                card_dot_color(card.kind, tokens),
            )
            .with_label(names.name)
            .with_tooltip(names.tooltip)
            .with_action(CardsAction::OpenDeckCard(index).into()),
        );
    }
    strip
}
