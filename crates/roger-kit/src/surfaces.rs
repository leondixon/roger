use crate::primitives::{label, paragraph};
use roger_core::{
    Border, CursorKind, FontWeight, ResolvedTokens, Role, Shadow, ThemeMode, UiAction,
};
use roger_layout::{Align, Element, LayoutStyle};

pub fn card(test_id: &str, tokens: &ResolvedTokens) -> Element {
    Element::column(Role::Region)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .p(tokens.space_4)
                .gap(tokens.space_3),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 14.0,
            spread: 0.0,
            color: tokens.shadow_pop,
        })
}

pub fn pill_surface(test_id: &str, focused: bool, tokens: &ResolvedTokens) -> Element {
    let border_color = if focused {
        tokens.accent_border
    } else {
        tokens.border_medium
    };

    Element::column(Role::Region)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .px(tokens.space_4)
                .py(tokens.space_3)
                .gap(tokens.space_2),
        )
        .with_background(tokens.bg_composer)
        .with_border(Border::new(1.0, border_color))
        .with_radius(tokens.radius_pill)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: tokens.shadow_pill,
        })
}

pub fn text_input(
    test_id: &str,
    value: &str,
    placeholder: &str,
    focused: bool,
    tokens: &ResolvedTokens,
) -> Element {
    let caret = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(2.0).h(16.0).shrink(0.0))
        .with_background(tokens.accent_color)
        .with_radius(1.0);

    let mut el = Element::row(Role::TextBox)
        .with_test_id(test_id)
        .with_label(placeholder)
        .with_value(value)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .min_h(28.0)
                .px(4.0)
                .py(4.0)
                .gap(2.0)
                .align(Align::Center)
                .clip(),
        )
        .with_action(UiAction::FocusComposer)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Text);

    if value.is_empty() {
        if focused {
            el = el.child(caret);
        }
        el = el.child(
            label(
                placeholder,
                tokens.size_ui,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    } else {
        el = el.child(
            paragraph(
                value,
                tokens.size_ui,
                tokens.text_primary,
                tokens.line_height,
            )
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        );
        if focused {
            el = el.child(caret);
        }
    }

    el
}

pub fn orbit_banner(
    test_id: &str,
    height: f32,
    time_sec: f32,
    active_workers: u32,
    tokens: &ResolvedTokens,
) -> Element {
    let dark_mode = tokens.theme == ThemeMode::Dark;
    Element::container(Role::Region)
        .with_test_id(test_id)
        .with_label("Orbit banner")
        .with_style(
            LayoutStyle::default()
                .w_full()
                .h(height)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_sidebar)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_lg)
        .child(
            Element::orbit25(time_sec, active_workers, dark_mode, tokens.accent_color)
                .with_style(LayoutStyle::default().w_full().h_full()),
        )
}
