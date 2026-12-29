use super::{press, status_color, Press};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CursorKind, DocumentsAction, FontWeight, IconKind, LinearAction, NativeAction, Role,
    UiAction,
};
use roger_kit::rich::MarkdownView;
use roger_kit::{label, mono_line, paragraph, popover as panel, scroll_area, wrapping_row};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{LinearCommand, LinearIssue};
use roger_state::features::linear::LINEAR_ISSUE_POPOVER;
use roger_state::logic::integrations::linear_mentions::{issue_code, issue_preview};
use roger_state::logic::threads::ticket_status::{
    linear_ticket_status, original_status_name, ticket_status_label,
};

const PLACEMENT: Placement = Placement {
    side: Side::Right,
    align: Align::Start,
    offset: 8.0,
};
const WIDTH: f32 = 320.0;
const MAX_HEIGHT: f32 = 480.0;
const SHOWN_LABELS: usize = 3;

pub(super) fn popover(ctx: &RenderCtx<'_>) -> Option<Element> {
    let selected = ctx.state.features.linear.selected.as_deref()?;
    let listed = ctx.state.linear_issue(selected)?;
    panel(ctx.ui, LINEAR_ISSUE_POPOVER, PLACEMENT, ctx.tokens, || {
        let detail = ctx.state.features.linear.issues.get(selected);
        content(ctx, &listed, detail)
    })
}

fn open_button(ctx: &RenderCtx<'_>, url: &str) -> Element {
    let tokens = ctx.tokens;
    let id = "linear-issue-open";
    let mut button = Element::row(Role::Button)
        .with_test_id(id)
        .with_label("Open in Linear")
        .with_action(UiAction::Native(NativeAction::OpenExternal(
            url.to_string(),
        )))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(8.0)
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .child(Element::icon(
            IconKind::ExternalLink,
            tokens.accent_text,
            10.0,
        ))
        .child(label("Open", 11.0, FontWeight::Medium, tokens.accent_text));
    if ctx.is_hovered(id) {
        button = button.with_background(tokens.bg_surface_hover);
    }
    button
}

fn content(ctx: &RenderCtx<'_>, listed: &LinearIssue, detail: Option<&LinearIssue>) -> Element {
    let tokens = ctx.tokens;
    let code = issue_code(listed).to_string();
    let height = (ctx.viewport.height - 16.0).min(MAX_HEIGHT);
    let mut body = scroll_area(ctx.ui, "linear-issue-body", tokens).with_style(
        LayoutStyle::column()
            .w_full()
            .px(14.0)
            .py(12.0)
            .gap(6.0)
            .shrink(1.0)
            .min_h(0.0)
            .clip(),
    );
    let mut actions = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .px(14.0)
            .py(10.0)
            .gap(8.0)
            .justify(Justify::End)
            .align(Align::Center)
            .shrink(0.0),
    );
    match detail {
        Some(issue) => {
            body = body.children(preview(ctx, issue));
            if !issue.url.is_empty() {
                actions = actions.child(open_button(ctx, &issue.url));
            }
        }
        None => {
            body = body
                .child(mono_line(&code, 11.0, tokens.text_muted))
                .child(paragraph(&listed.title, 13.0, tokens.text_strong, 1.35));
            let failed = ctx
                .state
                .load_error(LinearCommand::Issue { id: code.clone() })
                .is_some();
            let status = if failed {
                "Couldn’t load the description."
            } else {
                "Loading description…"
            };
            body = body.child(
                Element::row(Role::Region)
                    .with_test_id("linear-issue-status")
                    .with_label(status)
                    .child(label(
                        status,
                        12.0,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    )),
            );
            if !listed.url.is_empty() {
                actions = actions.child(open_button(ctx, &listed.url));
            }
        }
    }
    actions = actions.child(press(
        ctx,
        Press {
            id: "linear-issue-start",
            name: "Start",
            text: "Start",
            icon: None,
            primary: true,
            disabled: false,
            action: LinearAction::Start(listed.id.clone()),
        },
    ));
    Element::column(Role::Dialog)
        .with_label(format!("Linear issue {code} preview"))
        .with_style(LayoutStyle::column().w(WIDTH).max_h(height).clip())
        .child(body)
        .child(actions)
}

fn preview(ctx: &RenderCtx<'_>, issue: &LinearIssue) -> Vec<Element> {
    let tokens = ctx.tokens;
    let shown = issue_preview(issue);
    let mut meta = wrapping_row(6.0);
    meta.style = meta.style.w_full().shrink(0.0);
    meta = meta.child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
            .child(Element::icon(IconKind::Ticket, tokens.accent_text, 11.0))
            .child(mono_line(&shown.code, 11.0, tokens.accent_text)),
    );
    if !shown.status.is_empty() {
        let status = linear_ticket_status(shown.status_type.as_deref(), &shown.status);
        let color = status_color(status, tokens);
        let status_pill = Element::row(Role::Badge)
            .with_style(
                LayoutStyle::row()
                    .h(20.0)
                    .px(7.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(6.0)
            .child(Element::icon(super::status_icon(status), color, 12.0))
            .child(
                label(
                    ticket_status_label(status, &shown.status),
                    11.0,
                    FontWeight::Medium,
                    color,
                )
                .ellipsis(),
            );
        meta = meta.child(status_pill);
        if let Some(original) = original_status_name(status, &shown.status) {
            meta = meta.child(
                label(original, 11.0, FontWeight::Regular, tokens.text_muted).ellipsis(),
            );
        }
    }
    if !shown.priority.is_empty() {
        let priority = shown.priority.to_ascii_lowercase();
        let (ink, border) = if priority.contains("urgent") || priority.contains("high") {
            (tokens.warning, tokens.warning.with_alpha(0.35))
        } else {
            (tokens.text_muted, tokens.border_medium)
        };
        meta = meta.child(
            Element::row(Role::Badge)
                .with_style(
                    LayoutStyle::row()
                        .h(18.0)
                        .px(6.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_border(Border::new(1.0, border))
                .with_radius(999.0)
                .child(label(shown.priority.clone(), 10.0, FontWeight::Medium, ink)),
        );
    }
    let mut parts = vec![
        meta,
        paragraph(&shown.title, 13.0, tokens.text_strong, 1.35),
    ];

    if shown.description.is_empty() {
        parts.push(label(
            "No description",
            12.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    } else {
        let key = format!("linear-issue:{}", issue.id);
        let view = ctx.state.features.documents.view(&key);
        let document = key.clone();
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
        let mut markdown = MarkdownView::new(&key);
        markdown.size = 12.0;
        markdown.line_height = 1.45;
        markdown.gap = 5.0;
        markdown.statuses = Some(&no_status);
        markdown.events = Some(&events);
        markdown.state = Some(&view);
        parts.push(markdown.view(&shown.description, tokens));
    }

    let chip = |icon: IconKind, text: &str| {
        Element::row(Role::Region)
            .with_label(text)
            .with_style(
                LayoutStyle::row()
                    .gap(3.0)
                    .align(Align::Center)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .child(Element::icon(icon, tokens.text_muted, 10.0))
            .child(label(text, 11.0, FontWeight::Regular, tokens.text_muted).ellipsis())
    };
    let mut footer = wrapping_row(6.0);
    footer.style = footer.style.w_full().shrink(0.0);
    if !shown.assignee.is_empty() {
        let tip = format!("Assignee: {}", shown.assignee);
        footer = footer.child(
            chip(IconKind::User, &shown.assignee)
                .with_label(tip.clone())
                .with_tooltip(tip),
        );
    }
    for name in shown.labels.iter().take(SHOWN_LABELS) {
        footer = footer.child(chip(IconKind::Tag, name));
    }
    if shown.labels.len() > SHOWN_LABELS {
        footer = footer.child(label(
            format!("+{}", shown.labels.len() - SHOWN_LABELS),
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    if !shown.assignee.is_empty() || !shown.labels.is_empty() {
        parts.push(footer);
    }
    parts
}
