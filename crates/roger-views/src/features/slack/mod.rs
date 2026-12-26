use crate::main_view::RenderCtx;
use roger_core::{CursorKind, FontWeight, IconKind, Role, UiAction};
use roger_kit::label;
use roger_layout::{Align, Element, LayoutStyle};

pub fn pill(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let mut button = Element::row(Role::Button)
        .with_test_id("slack-pill")
        .with_label("Show Slack")
        .with_action(UiAction::ToggleSlackPanel)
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
        .with_radius(tokens.radius_sm)
        .child(Element::icon(
            IconKind::MessageSquare,
            tokens.text_muted,
            11.0,
        ))
        .child(label("Slack", 11.0, FontWeight::Regular, tokens.text_muted))
        .child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 11.0));
    if ctx.is_hovered("slack-pill") {
        button = button.with_background(tokens.bg_surface_hover);
    }
    Some(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .justify(roger_layout::Justify::End)
                    .shrink(0.0),
            )
            .child(button),
    )
}
