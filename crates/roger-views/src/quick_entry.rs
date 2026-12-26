use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, Edges, FontWeight, PixelSpriteKind, Role, Shadow, TextInputTarget, ThemeMode,
    UiAction,
};
use roger_kit::{composer_spans, label, send_button, text_field, FieldProps};
use roger_layout::{Align, Element, LayoutStyle};

pub fn build_quick_entry_view(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let dark = tokens.theme == ThemeMode::Dark;
    let can_send = !ctx.state.composer_text.trim().is_empty();

    let input = text_field(
        ctx.ui,
        "launcher-input",
        FieldProps {
            value: Some(&ctx.state.composer_text),
            placeholder: "Ask Roger anything...",
            size: 15.0,
            lines: 1..=3,
            on_submit: Some(UiAction::SubmitComposer),
            spans: composer_spans(&ctx.state.composer_text, tokens),
            catch_all: true,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_action(UiAction::FocusInput(TextInputTarget::Launcher))
    .with_style(
        LayoutStyle::default()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .px(2.0)
            .py(2.0),
    );

    let footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(10.0)
                .shrink(0.0),
        )
        .child(Element::pixel_art(PixelSpriteKind::RogerAppIcon, 18.0))
        .child(
            label(
                "↵ send · ⇧↵ newline · Esc close",
                11.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
        )
        .child(send_button(
            "launcher-send",
            can_send,
            false,
            28.0,
            UiAction::SubmitComposer,
            ctx.is_hovered("launcher-send"),
            tokens,
        ));

    let surface_bg = if dark {
        tokens.bg_composer
    } else {
        Color::WHITE
    };

    let card = Element::column(Role::Region)
        .with_test_id("quick-entry-pill")
        .with_label("Quick Entry")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h_full()
                .padding(Edges::new(14.0, 14.0, 10.0, 14.0))
                .gap(8.0)
                .clip(),
        )
        .with_background(surface_bg)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(18.0)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 4.0,
            blur: 14.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, if dark { 0.45 } else { 0.14 }),
        })
        .child(input)
        .child(footer);

    Element::column(Role::Window)
        .with_test_id("roger-window")
        .with_label("Roger Quick Entry")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .h_full()
                .padding(Edges::all(20.0))
                .clip(),
        )
        .child(card)
}
