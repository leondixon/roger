mod connection;
mod lightbox;
mod project_modal;
mod search;
mod toasts;
mod trust_banner;
mod update_pills;

pub use connection::{banners_height, connection_banners, first_load};
pub use lightbox::lightbox;
pub use project_modal::project_modal;
pub use search::search_palette;
pub use toasts::toast_stack;
pub use trust_banner::trust_banner;
pub use update_pills::update_pills;

use crate::main_view::RenderCtx;
use roger_core::{Border, CursorKind, IconKind, Role, UiAction};
use roger_layout::{Align, Element, Justify, LayoutStyle};

pub(crate) fn icon_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    name: &str,
    icon: IconKind,
    size: f32,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let background = if hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(name)
        .with_action(action)
        .with_cursor(CursorKind::Pointer)
        .with_background(background)
        .with_radius(size / 2.0)
        .with_style(
            LayoutStyle::row()
                .w(size)
                .h(size)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(Element::icon(icon, tokens.text_primary, size * 0.5));
    if ctx.is_focused(test_id) {
        button = button.with_border(Border::new(1.5, tokens.focus_ring));
    }
    button
}
