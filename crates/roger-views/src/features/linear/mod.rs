mod filter_menu;
mod pane;
mod popover;
mod wave;
pub use wave::AUTOPILOT_HINT;

use crate::main_view::RenderCtx;
use roger_core::{
    Color, CursorKind, FontWeight, IconKind, LinearAction, ResolvedTokens, Role, UiAction,
};
use roger_kit::label;
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::logic::threads::threads_hud::has_side_pane_room;
use roger_state::logic::threads::ticket_status::TicketStatus;

fn beside(ctx: &RenderCtx<'_>) -> bool {
    has_side_pane_room((ctx.viewport.width - 12.0).max(320.0))
}

pub fn pane_shown(ctx: &RenderCtx<'_>) -> bool {
    ctx.state.linear_pane_shown(beside(ctx))
}

pub fn pane_inline(ctx: &RenderCtx<'_>) -> bool {
    beside(ctx) && ctx.state.linear_pane_shown(true)
}

pub fn elements(ctx: &RenderCtx<'_>) -> Vec<Element> {
    let mut elements = vec![if pane_shown(ctx) {
        pane::pane(ctx, !beside(ctx))
    } else {
        pane::pill(ctx, beside(ctx))
    }];
    if ctx.state.features.linear.wave.manager.is_card_open {
        elements.push(wave::overlay(ctx));
    }
    elements
}

pub(crate) fn status_icon(status: Option<TicketStatus>) -> IconKind {
    match status {
        Some(TicketStatus::Triage) => IconKind::TicketTriage,
        Some(TicketStatus::Backlog) => IconKind::TicketBacklog,
        Some(TicketStatus::Todo) => IconKind::TicketTodo,
        Some(TicketStatus::InProgress) => IconKind::TicketInProgress,
        Some(TicketStatus::InReview) => IconKind::TicketInReview,
        Some(TicketStatus::Done) => IconKind::TicketDone,
        Some(TicketStatus::Cancelled) => IconKind::TicketCancelled,
        None => IconKind::TicketUnknown,
    }
}

pub(crate) fn status_color(status: Option<TicketStatus>, tokens: &ResolvedTokens) -> Color {
    match status {
        Some(TicketStatus::Triage) => tokens.ticket_triage,
        Some(TicketStatus::Backlog) => tokens.ticket_backlog,
        Some(TicketStatus::Todo) => tokens.ticket_todo,
        Some(TicketStatus::InProgress) => tokens.ticket_in_progress,
        Some(TicketStatus::InReview) => tokens.ticket_in_review,
        Some(TicketStatus::Done) => tokens.ticket_done,
        Some(TicketStatus::Cancelled) => tokens.ticket_cancelled,
        None => tokens.text_muted,
    }
}

fn ellipsize(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

pub(crate) fn tag(text: impl Into<String>, ink: Color, background: Color) -> Element {
    let text = text.into();
    Element::row(Role::Badge)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .px(4.0)
                .h(12.6)
                .align(Align::Center)
                .shrink(0.0)
                .min_w(0.0)
                .max_w_full(),
        )
        .with_background(background)
        .with_radius(999.0)
        .child(
            Element::text(
                text,
                roger_core::TextStyle {
                    font: roger_core::FontKind::Sans,
                    size: 9.0,
                    weight: FontWeight::Medium,
                    line_height: 1.4,
                    color: ink,
                    align: roger_core::TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        )
}

struct Press<'a> {
    id: &'a str,
    name: &'a str,
    text: &'a str,
    icon: Option<IconKind>,
    primary: bool,
    disabled: bool,
    action: LinearAction,
}

fn press(ctx: &RenderCtx<'_>, press: Press<'_>) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(press.id) && !press.disabled;
    let (background, ink) = match (press.primary, press.disabled) {
        (_, true) => (tokens.bg_surface_active, tokens.text_muted),
        (true, false) if hovered => (tokens.accent_hover, tokens.text_on_accent),
        (true, false) => (tokens.accent_color, tokens.text_on_accent),
        (false, false) if hovered => (tokens.bg_surface_hover, tokens.text_primary),
        (false, false) => (tokens.bg_surface, tokens.text_secondary),
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(press.id)
        .with_label(press.name)
        .with_action(UiAction::from(press.action))
        .with_disabled(press.disabled)
        .with_focusable(!press.disabled)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_sm)
        .with_background(background)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(10.0)
                .gap(5.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        );
    if let Some(icon) = press.icon {
        button = button.child(Element::icon(icon, ink, 11.0));
    }
    button.child(label(press.text, 11.0, FontWeight::Medium, ink))
}
