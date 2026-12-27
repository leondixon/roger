use super::head::{head_text_style, measure_head_text, meta_sep};
use crate::main_view::RenderCtx;
use roger_core::{
    Color, DocumentsAction, Edges, FontKind, FontWeight, IconKind, Role, TextAlign, TextStyle,
    UiAction,
};
use roger_kit::{button_with_kbd, hstack, rich::MarkdownView, spacer, ButtonVariant};
use roger_layout::{Align, Element, LayoutStyle};

pub(super) fn head(
    ctx: &RenderCtx<'_>,
    kind: &str,
    ink: Color,
    details: Vec<Element>,
    position: (usize, usize),
) -> Element {
    head_with_controls(ctx, kind, ink, details, None, position)
}

pub(super) fn head_with_controls(
    ctx: &RenderCtx<'_>,
    kind: &str,
    ink: Color,
    details: Vec<Element>,
    controls: Option<Element>,
    (index, total): (usize, usize),
) -> Element {
    let tokens = ctx.tokens;
    let label_ink = if kind == "Blocked" {
        tokens.text_secondary
    } else {
        ink
    };
    let mut left = Element::row(Role::Region)
        .with_normal_tracking()
        .with_style(
            LayoutStyle::row()
                .gap(7.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(1.0)
                .clip(),
        )
        .child(
            hstack(6.0)
                .child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                        .with_background(ink)
                        .with_radius(3.0),
                )
                .child(
                    Element::text(
                        kind,
                        head_text_style(FontKind::Sans, FontWeight::SemiBold, label_ink),
                    )
                    .with_letter_spacing_em(0.02),
                ),
        );
    for detail in details {
        left = left.child(meta_sep(tokens)).child(detail);
    }
    let pos = Element::text(
        format!("{} / {total}", index + 1),
        TextStyle {
            align: TextAlign::Right,
            ..head_text_style(FontKind::Mono, FontWeight::Regular, tokens.text_muted)
        },
    )
    .with_style(LayoutStyle::default().shrink(0.0));
    let right_gap = if kind == "MCP setup" { 14.0 } else { 8.0 };
    let mut right = hstack(right_gap);
    if let Some(controls) = controls {
        right = right.child(controls);
    }
    right = right.child(pos);

    Element::row(Role::Region)
        .with_test_id("card-head")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 11.0))
                .align(Align::Center)
                .gap(12.0)
                .shrink(0.0),
        )
        .child(left)
        .child(spacer())
        .child(right)
}

pub(super) fn body(ctx: &RenderCtx<'_>, id: &str) -> Element {
    roger_kit::scroll_area(ctx.ui, id, ctx.tokens).with_style(
        LayoutStyle::column()
            .w_full()
            .shrink(1.0)
            .min_h(0.0)
            .px(22.0)
            .py(18.0)
            .gap(14.0)
            .clip(),
    )
}

pub(super) fn row() -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .align(Align::Center)
            .gap(8.0)
            .shrink(0.0),
    )
}

pub(super) fn footer(left: Vec<Element>, right: Vec<Element>) -> Element {
    row()
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .children(left)
        .child(spacer())
        .children(right)
}

pub(super) struct CardButton<'a> {
    pub id: &'a str,
    pub label: String,
    pub variant: ButtonVariant,
    pub icon: Option<IconKind>,
    pub kbd: Option<&'a str>,
    pub action: UiAction,
    pub enabled: bool,
}

impl<'a> CardButton<'a> {
    pub fn new(id: &'a str, label: impl Into<String>, action: impl Into<UiAction>) -> Self {
        Self {
            id,
            label: label.into(),
            variant: ButtonVariant::Secondary,
            icon: None,
            kbd: None,
            action: action.into(),
            enabled: true,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn icon(mut self, icon: IconKind) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn kbd(mut self, kbd: &'a str) -> Self {
        self.kbd = Some(kbd);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn build_measured(self, ctx: &RenderCtx<'_>) -> (Element, f32) {
        let mut width = 22.0
            + measure_head_text(&self.label, FontKind::Sans.normal(), 12.0, FontWeight::Medium);
        if self.icon.is_some() {
            width += 19.0;
        }
        if let Some(kbd) = self.kbd {
            width +=
                21.0 + measure_head_text(kbd, FontKind::Mono.normal(), 10.0, FontWeight::Medium);
        }
        (self.build(ctx), width)
    }

    pub fn build(self, ctx: &RenderCtx<'_>) -> Element {
        let button = button_with_kbd(
            self.id,
            self.label,
            self.variant,
            self.icon,
            None,
            self.kbd,
            self.action,
            self.enabled && ctx.is_hovered(self.id),
            ctx.is_focused(self.id),
            ctx.tokens,
        )
        .with_disabled(!self.enabled);
        if self.enabled {
            button
        } else {
            button.with_effects(0.5, 0.0, 0.0)
        }
    }
}

pub(super) fn prose(text: impl Into<String>, size: f32, weight: FontWeight, ink: Color) -> Element {
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.45,
            color: ink,
            align: TextAlign::Left,
            wrap: true,
        },
    )
}

pub(super) fn heading(ctx: &RenderCtx<'_>, text: &str) -> Element {
    prose(text, 17.0, FontWeight::SemiBold, ctx.tokens.text_strong).with_role(Role::Heading)
}

pub(super) fn markdown(
    ctx: &RenderCtx<'_>,
    key: &str,
    text: &str,
    task_id: Option<&str>,
) -> Element {
    let view = ctx.state.features.documents.view(key);
    let events = |event| {
        Some(
            DocumentsAction::Event {
                document: key.to_string(),
                task_id: task_id.map(str::to_string),
                chat_id: None,
                event,
            }
            .into(),
        )
    };
    let marks = crate::features::status_chips::status_marks(ctx);
    let mut markdown = MarkdownView::new(key);
    markdown.statuses = Some(&marks);
    markdown.size = 13.0;
    markdown.line_height = 1.5;
    markdown.events = Some(&events);
    markdown.state = Some(&view);
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(markdown.view(text, ctx.tokens))
}
