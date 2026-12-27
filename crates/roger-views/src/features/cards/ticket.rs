use super::plan_replies::markdown;
use crate::features::linear::{status_color, status_icon};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, FontWeight, IconKind, NativeAction, Role, UiAction,
};
use roger_kit::{label, paragraph, spacer};
use roger_layout::{Align, Element, LayoutStyle};
use roger_state::logic::threads::ticket_status::{linear_ticket_status, ticket_status_label};

pub(crate) fn ticket_context(ctx: &RenderCtx<'_>, decision_id: &str, key: &str) -> Option<Element> {
    let tokens = ctx.tokens;
    let shown = ctx.state.ticket_issue(key)?;
    let open = ctx.state.ticket_context_open(decision_id);
    let toggle = "plan-ticket-toggle";
    let mut header = Element::row(Role::Button)
        .with_test_id(toggle)
        .with_label(format!("{key} {}", shown.title))
        .with_selected(open)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_action(CardsAction::ToggleTicketContext(decision_id.to_string()).into())
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(8.0)
                .align(Align::Center)
                .clip(),
        )
        .child(ctx.rotated_icon(
            format!("plan-ticket-chev:{decision_id}"),
            IconKind::ChevronRight,
            tokens.text_muted,
            13.0,
            if open {
                std::f32::consts::FRAC_PI_2
            } else {
                0.0
            },
            100,
        ))
        .child(label(key, 11.0, FontWeight::SemiBold, tokens.accent_text));
    if !shown.status.is_empty() {
        let status = linear_ticket_status(shown.status_type, shown.status);
        let color = status_color(status, tokens);
        header = header.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .h(18.0)
                        .px(6.0)
                        .gap(4.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(color.with_alpha(0.14))
                .with_border(Border::new(1.0, color.with_alpha(0.32)))
                .with_radius(999.0)
                .child(Element::icon(status_icon(status), color, 10.0))
                .child(label(
                    ticket_status_label(status, shown.status),
                    10.5,
                    FontWeight::Medium,
                    color,
                )),
        );
    }
    header = header.child(
        label(shown.title, 12.0, FontWeight::Medium, tokens.text_primary).ellipsis(),
    );
    if !open {
        header = header.child(spacer()).child(label(
            "Details",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    let mut top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
        .child(header);
    if !shown.url.is_empty() {
        let id = "plan-ticket-open";
        let ink = if ctx.is_hovered(id) {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let name = format!("Open {key} in Linear");
        top = top.child(
            Element::row(Role::Button)
                .with_test_id(id)
                .with_label(name.as_str())
                .with_tooltip(name)
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_action(UiAction::Native(NativeAction::OpenExternal(
                    shown.url.to_string(),
                )))
                .with_style(LayoutStyle::row().p(2.0).shrink(0.0))
                .child(Element::icon(IconKind::ExternalLink, ink, 12.0)),
        );
    }
    let mut context = Element::column(Role::Region)
        .with_label(format!("Linear issue {key}"))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .px(12.0)
                .py(9.0)
                .gap(8.0)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(top);
    if let Some(description) = shown.description.filter(|_| open) {
        let desc = if description.is_empty() {
            paragraph("No description", 12.0, tokens.text_muted, 1.45)
        } else {
            let mut area = roger_kit::scroll_area(ctx.ui, &format!("plan-ticket-scroll:{key}"), tokens)
                .child(markdown(ctx, format!("plan-ticket:{key}"), "", description));
            area.style.max_height = roger_layout::Dim::Px(110.0);
            area.style.width = roger_layout::Dim::Percent(100.0);
            area
        };
        context = context.child(desc);
    }
    Some(context)
}
