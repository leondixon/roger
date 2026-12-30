use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, CardsAction, CursorKind, Edges, FontWeight, IconKind, Role, UiAction,
    UiCommand,
};
use roger_kit::{label, menu, MenuItem};
use roger_layout::{Align, Element, LayoutStyle, Placement, Side};
use roger_protocol::OrchDecision;
use roger_state::features::cards::routing::{
    CardRoutingOffer, RoutingRow, ROUTING_MENU, ROUTING_PILL,
};

fn heading(id: &str, text: &str) -> MenuItem {
    MenuItem::new(id, text, UiAction::NoOp).disabled(true)
}

fn item(decision: &OrchDecision, row: RoutingRow) -> MenuItem {
    let action = CardsAction::SetRouting {
        decision_id: decision.id.clone(),
        routing: row.routing,
    };
    let item = MenuItem::new(row.id, row.name, action.into()).checked(row.checked);
    match row.blocked {
        Some(reason) => item.plain_hint(reason).disabled(true),
        None => item.plain_hint(row.hint),
    }
}

pub(super) fn routing_row(
    ctx: &RenderCtx<'_>,
    decision: &OrchDecision,
    offer: CardRoutingOffer,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(ROUTING_PILL) || ctx.is_focused(ROUTING_PILL);
    let mut pill = Element::row(Role::Button)
        .with_test_id(ROUTING_PILL)
        .with_label(format!("Continue on {}", offer.name))
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: ROUTING_MENU.to_string(),
            anchor: AnchorTo::Node(ROUTING_PILL.to_string()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(
            1.0,
            if hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_sm)
        .child(label(&offer.name, 12.0, FontWeight::Medium, tokens.text_strong))
        .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));
    if let Some(note) = offer.note {
        pill = pill.with_tooltip(note);
    }
    let (detail, ink) = match offer.blocked {
        Some(reason) => (format!("{} — {reason}", offer.detail), tokens.warning),
        None => (offer.detail, tokens.text_muted),
    };
    let items = [heading("card-routing-presets", "Preset")]
        .into_iter()
        .chain(offer.presets.into_iter().map(|row| item(decision, row)))
        .chain([heading("card-routing-slots", "Difficulty").separator_before()])
        .chain(offer.slots.into_iter().map(|row| item(decision, row)))
        .collect();
    let placement = Placement {
        side: Side::Top,
        align: Align::Start,
        offset: 6.0,
    };
    Element::row(Role::Region)
        .with_test_id("card-routing-row")
        .with_label("Model for this thread")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(10.0, 22.0, 0.0, 22.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label("Continue on", 12.0, FontWeight::Regular, tokens.text_muted))
        .child(pill)
        .child(
            label(detail, 12.0, FontWeight::Regular, ink)
                .ellipsis()
                .with_test_id("card-routing-detail"),
        )
        .children(menu(ctx.ui, ROUTING_MENU, placement, items, tokens))
}
