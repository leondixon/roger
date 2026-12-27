use crate::features::linear::{status_color, status_icon};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, DocumentsAction, Edges, FontKind, FontWeight, IconKind,
    NativeAction, Role, TextAlign, TextStyle, UiAction,
};
use roger_kit::rich::MarkdownView;
use roger_kit::{label, paragraph, spacer};
use roger_layout::{Align, Element, Justify, LayoutStyle};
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
                .px(10.0)
                .py(7.0)
                .gap(7.0)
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
        .child(
            Element::text(
                key,
                TextStyle {
                    font: FontKind::Mono,
                    size: 11.0,
                    weight: FontWeight::SemiBold,
                    line_height: 1.3,
                    color: tokens.accent_text,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );
    if ctx.is_hovered(toggle) {
        header = header.with_background(tokens.text_primary.with_alpha(0.035));
    }
    if !shown.status.is_empty() {
        let status = linear_ticket_status(shown.status_type, shown.status);
        let color = status_color(status, tokens);
        header = header.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .h(19.0)
                        .px(7.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_border(Border::new(1.0, tokens.border_medium))
                .with_radius(6.0)
                .child(Element::icon(status_icon(status), color, 12.0))
                .child(label(
                    ticket_status_label(status, shown.status),
                    11.0,
                    FontWeight::Medium,
                    color,
                )),
        );
    }
    header = header.child(
        label(shown.title, 12.5, FontWeight::Medium, tokens.text_primary).ellipsis(),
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
        .with_style(LayoutStyle::row().w_full().gap(4.0).align(Align::Center))
        .child(header);
    if !shown.url.is_empty() {
        let id = "plan-ticket-open";
        let hovered = ctx.is_hovered(id);
        let ink = if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let name = format!("Open {key} in Linear");
        let mut ext = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name.as_str())
            .with_tooltip(name)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_action(UiAction::Native(NativeAction::OpenExternal(
                shown.url.to_string(),
            )))
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .w(26.0)
                    .h(26.0)
                    .margin(Edges::new(0.0, 4.0, 0.0, 0.0))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(IconKind::ExternalLink, ink, 12.0));
        if hovered {
            ext = ext.with_background(tokens.bg_surface_hover);
        }
        top = top.child(ext);
    }
    let mut context = Element::column(Role::Region)
        .with_label(format!("Linear issue {key}"))
        .with_style(LayoutStyle::column().w_full().shrink(0.0).clip())
        .with_background(tokens.text_primary.with_alpha(0.02))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(8.0)
        .child(top);
    if let Some(description) = shown.description.filter(|_| open) {
        let desc = if description.is_empty() {
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().padding(Edges::new(0.0, 10.0, 8.0, 30.0)))
                .child(paragraph("No description", 12.0, tokens.text_muted, 1.45))
        } else {
            let doc_key = format!("plan-ticket:{key}");
            let view = ctx.state.features.documents.view(&doc_key);
            let document = doc_key.clone();
            let events = move |event| {
                Some(
                    DocumentsAction::Event {
                        document: document.clone(),
                        task_id: None,
                        chat_id: None,
                        event,
                    }
                    .into(),
                )
            };
            let no_status = |_: &str, _: &str| None;
            let mut rendered = MarkdownView::new(&doc_key);
            rendered.size = 12.0;
            rendered.line_height = 1.45;
            rendered.gap = 4.0;
            rendered.statuses = Some(&no_status);
            rendered.events = Some(&events);
            rendered.state = Some(&view);
            let mut area = roger_kit::scroll_area(ctx.ui, &format!("plan-ticket-scroll:{key}"), tokens)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::new(0.0, 10.0, 8.0, 30.0))
                        .clip(),
                )
                .child(rendered.view(description, tokens));
            area.style.max_height = roger_layout::Dim::Px(110.0);
            area
        };
        context = context.child(desc);
    }
    Some(context)
}
