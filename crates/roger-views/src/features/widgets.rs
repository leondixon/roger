use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Color, Edges, FontKind, FontWeight, IconKind, Role, Selectable, TextAlign,
    TextStyle, UiAction,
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

pub fn banner(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    tone: Tone,
    title: &str,
    message: &str,
    actions: Vec<Element>,
) -> Element {
    let tokens = ctx.tokens;
    let (background, _border, foreground) = tone.colors(tokens);
    let icon = match tone {
        Tone::Danger => IconKind::CircleAlert,
        Tone::Warning => IconKind::AlertTriangle,
        Tone::Success => IconKind::CircleCheck,
        Tone::Accent | Tone::Neutral | Tone::Muted | Tone::Merged => IconKind::Info,
    };
    let leading = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::new(1.0, 0.0, 0.0, 0.0))
                .shrink(0.0),
        )
        .child(Element::icon(icon, foreground, 16.0));
    let mut words = Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0).gap(2.0));
    if !title.is_empty() {
        words = words.child(Element::text(
            title,
            TextStyle {
                font: FontKind::Sans,
                size: tokens.size_base,
                weight: FontWeight::SemiBold,
                line_height: 1.45,
                color: tokens.text_strong,
                align: TextAlign::Left,
                wrap: true,
            },
        ));
    }
    if !message.is_empty() {
        words = words.child(
            wrapped(message, tokens.size_base, tokens.text_primary).with_selectable(Selectable {
                key: format!("banner-msg:{test_id}"),
                brk: BlockBreak::Paragraph,
                ..Selectable::default()
            }),
        );
    }
    let role = if tone == Tone::Danger {
        Role::Alert
    } else {
        Role::Status
    };
    let mut row = Element::row(role)
        .with_test_id(test_id)
        .with_label(if title.is_empty() { message } else { title })
        .with_value(message)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .shrink(0.0)
                .gap(10.0)
                .padding(Edges::xy(12.0, 10.0))
                .align(Align::Start),
        )
        .with_background(background)
        .with_radius(tokens.radius_md)
        .child(leading)
        .child(words);
    if !actions.is_empty() {
        row = row.child(roger_kit::wrapping_row(6.0).children(actions));
    }
    row
}

pub fn wrapped(text: impl Into<String>, size: f32, color: Color) -> Element {
    roger_kit::paragraph(text, size, color, 1.45)
}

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
        column = column.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .gap(8.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .wrapping()
                        .min_w(0.0)
                        .max_w_full(),
                )
                .children(actions),
        );
    }
    column
}

pub fn loading(ctx: &RenderCtx<'_>, test_id: &str, text: &str) -> Element {
    empty_state(ctx, test_id, text, "", Vec::new())
}
