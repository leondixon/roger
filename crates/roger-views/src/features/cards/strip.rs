use super::deck::card_dot_color;
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, Border, CardsAction, CursorKind, Edges, FontKind, FontWeight, LayerKind, Role,
    ScrollAxis, Shadow, TextAlign, TextStyle,
};
use roger_kit::{label, quiet_scroll_area, scroll_axis};
use roger_layout::{Align, Element, LayerSpec, LayoutStyle, Placement, Side};
use roger_protocol::OrchDecision;
use roger_state::logic::threads::assignments::{
    secondary_ticket_id, thread_display_title, thread_label, thread_ticket_id,
};
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::{AppState, DeckCard, DeckCardKind};

pub(crate) struct CardNames {
    pub tab: String,
    pub name: String,
    pub title: String,
    pub meta: String,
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
            title: card.title.clone(),
            meta: kind.to_string(),
            tooltip: format!("{}\n{kind}", card.title),
        };
    };
    let prefixes = state
        .projects
        .iter()
        .map(|project| (project.id.clone(), project.ticket_prefix.clone()))
        .collect();
    let kind = if card.kind == DeckCardKind::Thread {
        describe_thread_status(task).label
    } else if card.kind == DeckCardKind::Decision
        && (card
            .decision_id
            .as_deref()
            .and_then(|id| state.decision_by_id(id))
            .is_some_and(OrchDecision::is_safeguard_block)
            || task.is_safeguard_blocked())
    {
        "Blocked by safeguards"
    } else {
        kind
    };
    let tab = thread_ticket_id(task, &prefixes).unwrap_or_else(|| kind.to_string());
    let mut meta = vec![kind.to_string()];
    meta.extend(secondary_ticket_id(task, &prefixes));
    if let Some(name) = asking_subthread(state, card) {
        meta.push(format!("from {name}"));
    }
    let meta = meta.join(" · ");
    let title = thread_display_title(task, &prefixes).to_string();
    CardNames {
        tab,
        name: format!("Open {} — {meta}", thread_label(task, &prefixes)),
        tooltip: format!("{title}\n{meta}"),
        title,
        meta,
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
        .child(Element::text(
            text,
            TextStyle {
                font: FontKind::Sans,
                size: 13.0,
                weight: FontWeight::Medium,
                line_height: 1.45,
                color: if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
                align: TextAlign::Left,
                wrap: false,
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
    let strip = quiet_scroll_area(ctx.ui, "orbit-card-strip", tokens);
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
        .with_background(tokens.glass_pill_bg)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(12.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: tokens.shadow_pop,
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
        let id = format!("orbit-card-{index}");
        let mut item = pill(ctx, &id, names.tab, card_dot_color(card.kind, tokens))
            .with_label(names.name)
            .with_action(CardsAction::OpenDeckCard(index).into());
        if ctx.is_hovered(&id) || (ctx.ui.shows_ring() && ctx.is_focused(&id)) {
            item = item.child(
                Element::column(Role::Tooltip)
                    .with_test_id("orbit-card-strip-tip")
                    .with_label(names.title.clone())
                    .with_style(
                        LayoutStyle::column()
                            .max_w(300.0)
                            .padding(Edges::xy(10.0, 7.0))
                            .gap(2.0),
                    )
                    .with_background(tokens.glass_pill_bg)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(tokens.radius_md)
                    .with_shadow(Shadow {
                        offset_x: 0.0,
                        offset_y: 10.0,
                        blur: 28.0,
                        spread: 0.0,
                        color: tokens.shadow_pop,
                    })
                    .with_layer(LayerSpec {
                        kind: LayerKind::Tooltip,
                        anchor: Some(Anchor::Node(id)),
                        placement: Placement {
                            side: Side::Bottom,
                            align: Align::Center,
                            offset: 8.0,
                        },
                        dismiss: None,
                        takes_focus: false,
                        autofocus: None,
                        inert: true,
                    })
                    .child(Element::text(
                        names.title,
                        TextStyle {
                            font: FontKind::Sans,
                            size: 11.0,
                            weight: FontWeight::SemiBold,
                            line_height: 1.35,
                            color: tokens.text_primary,
                            align: TextAlign::Left,
                            wrap: true,
                        },
                    ))
                    .child(
                        label(names.meta, 11.0, FontWeight::Regular, tokens.text_secondary)
                            .ellipsis(),
                    ),
            );
        }
        strip = strip.child(item);
    }
    strip
}
