use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, InspectorTab, Role,
    TextAlign, TextStyle, UiAction,
};
use roger_kit::label;
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::OrchTask;
use roger_state::logic::review::checks::{
    review_checks, ReviewCheckItem, ReviewCheckTarget, ReviewCheckTone,
};

pub(super) fn checks_strip(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let run = ctx.state.card_run(&task.id);
    let items = review_checks(task, run.as_deref());
    if items.is_empty() {
        return None;
    }
    let chips = items
        .into_iter()
        .enumerate()
        .map(|(index, item)| check_chip(ctx, task, index, &item));
    Some(
        Element::row(Role::Region)
            .with_test_id("review-checks-strip")
            .with_label("Checks")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0)
                    .clip(),
            )
            .children(chips),
    )
}

fn check_chip(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    index: usize,
    item: &ReviewCheckItem,
) -> Element {
    let tokens = ctx.tokens;
    let id = format!("review-check-{index}");
    let hovered = ctx.is_hovered(&id);
    let focused = ctx.is_focused(&id);
    let (icon, icon_color, border_color, detail_color) = match item.tone {
        ReviewCheckTone::Success => (
            IconKind::Check,
            tokens.success,
            tokens.border_subtle,
            tokens.text_muted,
        ),
        ReviewCheckTone::Danger => (
            IconKind::X,
            tokens.danger,
            tokens.danger.with_alpha(0.35),
            tokens.danger,
        ),
        ReviewCheckTone::Warning => (
            IconKind::AlertTriangle,
            tokens.warning,
            tokens.warning.with_alpha(0.35),
            tokens.warning,
        ),
        ReviewCheckTone::Accent => (
            IconKind::Clock,
            tokens.accent_text,
            tokens.border_subtle,
            tokens.text_muted,
        ),
        ReviewCheckTone::Neutral => (
            IconKind::Terminal,
            tokens.text_muted,
            tokens.border_subtle,
            tokens.text_muted,
        ),
    };
    let tab = match item.target {
        ReviewCheckTarget::Activity => InspectorTab::Activity,
        ReviewCheckTarget::Run => InspectorTab::Run,
    };
    let action = UiAction::OpenInspector {
        task_id: task.id.clone(),
        tab,
    };
    let border = if focused {
        tokens.focus_ring
    } else if hovered {
        tokens.border_medium
    } else {
        border_color
    };
    let bg = if hovered || focused {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let accessible = if item.detail.is_empty() {
        item.label.clone()
    } else {
        format!("{}: {}", item.label, item.detail)
    };
    let mut chip = Element::row(Role::Button)
        .with_test_id(&id)
        .with_label(accessible)
        .with_tooltip(item.tooltip.clone())
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(8.0, 3.0))
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(10.0)
        .child(Element::icon(icon, icon_color, 11.0))
        .child(label(
            item.label.clone(),
            11.5,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ));
    if !item.detail.is_empty() {
        chip = chip.child(Element::text(
            item.detail.clone(),
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: detail_color,
                align: TextAlign::Left,
                wrap: false,
            },
        ));
    }
    chip
}
