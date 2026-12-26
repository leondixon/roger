use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, Edges, FontKind, FontWeight, IconKind, Role, TextAlign, TextStyle, UiAction,
};
use roger_kit::{button, label, ButtonVariant, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};

pub fn small_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    action: UiAction,
) -> Element {
    let mut el = button(
        test_id,
        text,
        variant,
        icon,
        action,
        ctx.is_hovered(test_id),
        ctx.is_focused(test_id),
        ctx.tokens,
    );
    el.style.height = Dim::Px(26.0);
    el.style.padding = Edges::xy(10.0, 0.0);
    el
}

pub fn icon_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    name: &str,
    icon: IconKind,
    action: UiAction,
) -> Element {
    let mut el = small_button(ctx, test_id, "", ButtonVariant::Ghost, Some(icon), action)
        .with_label(name)
        .with_tooltip(name);
    el.style.width = Dim::Px(26.0);
    el.style.padding = Edges::default();
    el
}

pub fn text_line(text: impl Into<String>, size: f32, color: Color) -> Element {
    label(text, size, FontWeight::Regular, color)
}

/// A notice with a title, a message and its buttons.
pub fn banner(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    tone: Tone,
    title: &str,
    message: &str,
    actions: Vec<Element>,
) -> Element {
    let tokens = ctx.tokens;
    let (background, border, foreground) = tone.colors(tokens);
    let mut words = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0).gap(2.0));
    if !title.is_empty() {
        words = words.child(label(
            title,
            tokens.size_sm,
            FontWeight::SemiBold,
            foreground,
        ));
    }
    if !message.is_empty() {
        words = words.child(wrapped(message, tokens.size_sm, tokens.text_secondary));
    }
    Element::row(Role::Alert)
        .with_test_id(test_id)
        .with_label(if title.is_empty() { message } else { title })
        .with_value(message)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .gap(10.0)
                .padding(Edges::xy(12.0, 8.0))
                .align(Align::Center),
        )
        .with_background(background)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(words)
        .children(actions)
}

pub fn wrapped(text: impl Into<String>, size: f32, color: Color) -> Element {
    roger_kit::paragraph(text, size, color, 1.45)
}

/// A centred title and explanation for a pane with nothing in it.
pub fn empty_state(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    title: &str,
    description: &str,
    actions: Vec<Element>,
) -> Element {
    let tokens = ctx.tokens;
    let centred = |text: &str, size: f32, weight: FontWeight, color: Color| {
        Element::text(
            text,
            TextStyle {
                font: FontKind::Sans,
                size,
                weight,
                line_height: 1.45,
                color,
                align: TextAlign::Center,
                wrap: true,
            },
        )
    };
    let mut column = Element::column(Role::Region)
        .with_test_id(test_id)
        .with_label(title)
        .with_value(description)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .gap(8.0)
                .p(24.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .child(centred(
            title,
            tokens.size_base,
            FontWeight::SemiBold,
            tokens.text_strong,
        ));
    if !description.is_empty() {
        let mut text = centred(
            description,
            tokens.size_sm,
            FontWeight::Regular,
            tokens.text_muted,
        );
        text.style.max_width = Dim::Px(420.0);
        column = column.child(text);
    }
    if !actions.is_empty() {
        column = column.child(roger_kit::hstack(8.0).children(actions));
    }
    column
}

pub fn loading(ctx: &RenderCtx<'_>, test_id: &str, text: &str) -> Element {
    empty_state(ctx, test_id, text, "", Vec::new())
}
