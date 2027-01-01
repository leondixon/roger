use crate::features::widgets::{banner, loading, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DocumentsAction, Edges, FontKind, FontWeight, IconKind,
    InspectorAction, MdEvent, Role, TextAlign, TextStyle,
};
use roger_kit::{
    label, rich::MarkdownView, virtual_list_around, wrapping_row, ButtonVariant, Tone,
};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_protocol::{
    format_tool_activity, ModelChange, OrchTask, OrchTaskMessage, TaskCommand, ToolCallRecord,
};
use roger_state::logic::integrations::models::format_task_model_label;
use roger_state::logic::threads::activity::format_steps_label;
use roger_state::logic::threads::model_switch::{is_visible_switch, model_at, switch_line};
use roger_state::logic::threads::status_ref_text::strip_status_refs;

const LOG_MAX_HEIGHT: f32 = 360.0;

enum Row<'a> {
    Live,
    DetailError(&'a str),
    DetailLoading,
    Message(&'a OrchTaskMessage),
    ModelChange(&'a ModelChange),
    NoSteps,
}

pub(super) fn steps(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let open = ctx.state.steps_shown(&task.id);
    let section = Element::column(Role::Region)
        .with_label("Raw tool calls and dialogue")
        .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center))
                .child(toggle(ctx, task, open)),
        );
    if open {
        section.child(log(ctx, task))
    } else {
        section
    }
}

fn toggle(ctx: &RenderCtx<'_>, task: &OrchTask, open: bool) -> Element {
    let tokens = ctx.tokens;
    let messages = messages(ctx, task);
    let recorded: usize = messages.iter().map(|m| m.tool_calls.len()).sum();
    let text = format_steps_label(recorded + live_tools(ctx, task).len(), messages.len());
    let icon = if open {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let id = format!("card-steps-toggle-{}", task.id);
    let hovered = ctx.is_hovered(&id);
    let focused = ctx.is_focused(&id);
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let border = if focused {
        tokens.focus_ring
    } else if hovered {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text.clone())
        .with_checked(Some(open))
        .with_style(
            LayoutStyle::row()
                .h(30.0)
                .px(11.0)
                .gap(6.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .with_action(InspectorAction::ToggleSteps(task.id.clone()).into())
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 13.0))
        .child(Element::icon(IconKind::Wrench, fg, 11.0))
        .child(label(text, tokens.size_xs, FontWeight::Medium, fg))
}

fn log(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let rows = rows(ctx, task);
    let id = format!("card-steps-{}", task.id);
    let at_top = ctx
        .ui
        .scroll
        .get(&id)
        .is_none_or(|scroll| scroll.offset().y <= 0.5);
    let focus_row = ctx
        .state
        .focused_step_message(&task.id)
        .filter(|_| at_top)
        .and_then(|focus| {
            rows.iter()
                .position(|row| matches!(row, Row::Message(m) if m.id == focus))
        });
    let mut list = virtual_list_around(ctx.ui, &id, rows.len(), 36.0, focus_row, ctx.tokens, |index| {
        let top = if index == 0 { 0.0 } else { 10.0 };
        Element::column(Role::ListItem)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::new(top, 0.0, 0.0, 0.0)),
            )
            .child(row(ctx, task, &rows[index]))
    });
    list.style = list.style.w_full().max_h(LOG_MAX_HEIGHT).shrink(0.0);
    list.with_label("Steps")
}

fn messages<'a>(ctx: &RenderCtx<'a>, task: &OrchTask) -> &'a [OrchTaskMessage] {
    ctx.state
        .task_messages
        .get(&task.id)
        .map_or(&[], Vec::as_slice)
}

fn rows<'a>(ctx: &RenderCtx<'a>, task: &OrchTask) -> Vec<Row<'a>> {
    let state = ctx.state;
    let command = TaskCommand::Detail {
        task_id: task.id.clone(),
    };
    let error = state.load_error(command.clone());
    let loading = state.is_loading(command);
    let messages = messages(ctx, task);
    let live = has_live_turn(ctx, task);
    let mut rows = Vec::with_capacity(messages.len() + 2);
    if live {
        rows.push(Row::Live);
    }
    if let Some(error) = error {
        rows.push(Row::DetailError(error));
    }
    let mut switches = ctx
        .state
        .task_model_changes(&task.id)
        .iter()
        .filter(|change| is_visible_switch(change))
        .peekable();
    for message in messages {
        while let Some(change) = switches.next_if(|c| c.created_at <= message.created_at) {
            rows.push(Row::ModelChange(change));
        }
        rows.push(Row::Message(message));
    }
    rows.extend(switches.map(Row::ModelChange));
    if !messages.is_empty() {
        return rows;
    }
    if loading {
        rows.push(Row::DetailLoading);
    } else if error.is_none() && !live {
        rows.push(Row::NoSteps);
    }
    rows
}

fn live_tools<'a>(ctx: &RenderCtx<'a>, task: &OrchTask) -> &'a [ToolCallRecord] {
    ctx.state
        .features
        .inspector
        .tool_calls
        .get(&task.id)
        .map_or(&[], Vec::as_slice)
}

fn has_live_turn(ctx: &RenderCtx<'_>, task: &OrchTask) -> bool {
    !live_tools(ctx, task).is_empty() || ctx.state.features.inspector.previews.contains_key(&task.id)
}

fn row(ctx: &RenderCtx<'_>, task: &OrchTask, row: &Row<'_>) -> Element {
    let tokens = ctx.tokens;
    match row {
        Row::Live => live_card(ctx, task),
        Row::DetailError(error) => banner(
            ctx,
            "card-detail-error",
            Tone::Danger,
            "",
            error,
            vec![small_button(
                ctx,
                "card-steps-retry",
                "Retry",
                ButtonVariant::Secondary,
                None,
                InspectorAction::Reload(task.id.clone()).into(),
            )],
        ),
        Row::DetailLoading => loading(ctx, "card-detail-loading", "Loading steps"),
        Row::Message(message) => message_row(ctx, task, message),
        Row::ModelChange(change) => model_change_row(ctx, change),
        Row::NoSteps => text_line(
            "No recorded steps for this thread yet.",
            tokens.size_xs,
            tokens.text_muted,
        ),
    }
}

fn flexible(mut element: Element) -> Element {
    element.style.flex_grow = 1.0;
    element.style.flex_shrink = 1.0;
    element.style.min_width = Dim::Px(0.0);
    element
}

fn tool_row(ctx: &RenderCtx<'_>, call: &ToolCallRecord) -> Element {
    let tokens = ctx.tokens;
    let summary = format_tool_activity(call);
    Element::row(Role::ListItem)
        .with_label(summary.clone())
        .with_value(call.status.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(8.0, 4.0))
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_sm)
        .child(Element::icon(IconKind::Wrench, tokens.text_muted, 11.0))
        .child(flexible(
            Element::text(
                summary,
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::Regular,
                    line_height: 1.35,
                    color: tokens.text_secondary,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        ))
        .child(label(
            call.status.clone(),
            tokens.size_2xs,
            FontWeight::Regular,
            tokens.text_muted,
        ))
}

fn live_card(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let bg = crate::features::settings::widgets::mix(tokens.bg_elevated, tokens.success, 0.10);
    let mut card = Element::column(Role::Region)
        .with_test_id("card-live-steps")
        .with_label("Live tool calls")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(12.0, 10.0)),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, tokens.success.with_alpha(0.36)))
        .with_radius(tokens.radius_md)
        .children(live_tools(ctx, task).iter().map(|c| tool_row(ctx, c)));
    if let Some(preview) = ctx.state.features.inspector.previews.get(&task.id) {
        card = card.child(wrapped(
            strip_status_refs(preview),
            tokens.size_xs,
            tokens.text_secondary,
        ));
    }
    card
}

fn model_change_row(ctx: &RenderCtx<'_>, change: &ModelChange) -> Element {
    let tokens = ctx.tokens;
    let text = switch_line(change, ctx.state.features.settings.models.as_ref());
    Element::row(Role::Region)
        .with_test_id(format!("card-model-change-{}", change.id))
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .px(14.0)
                .align(Align::Center),
        )
        .child(Element::icon(IconKind::ArrowUpDown, tokens.text_muted, 11.0))
        .child(flexible(wrapped(text, tokens.size_2xs, tokens.text_muted)))
}

fn message_row(ctx: &RenderCtx<'_>, task: &OrchTask, message: &OrchTaskMessage) -> Element {
    let tokens = ctx.tokens;
    let worker = message.role == "assistant";
    let who = if worker { "THREAD WORKER" } else { "PROMPT" };
    let model = worker
        .then(|| {
            let changes = ctx.state.task_model_changes(&task.id);
            let model = model_at(changes, &message.created_at, &task.model);
            format_task_model_label(model, ctx.state.features.settings.models.as_ref())
        })
        .filter(|model| !model.is_empty());
    let heading = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
        .child(
            label(who, tokens.size_2xs, FontWeight::SemiBold, tokens.text_muted)
                .with_letter_spacing_em(0.03),
        )
        .children(model.map(|model| {
            label(model, tokens.size_2xs, FontWeight::Regular, tokens.text_muted)
                .with_test_id(format!("card-message-model-{}", message.id))
        }));
    let focused = ctx.state.focused_step_message(&task.id) == Some(message.id.as_str());
    let mut column = Element::column(Role::ListItem)
        .with_test_id(format!("card-message-{}", message.id))
        .with_label(if worker { "Thread worker" } else { "Prompt" })
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(8.0)
                .padding(Edges::xy(14.0, 12.0)),
        )
        .with_radius(tokens.radius_md)
        .with_selected(focused)
        .with_background(if focused {
            tokens.accent_soft
        } else if worker {
            tokens.bg_elevated
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
        ))
        .child(heading)
        .children(message.tool_calls.iter().map(|c| tool_row(ctx, c)));
    if !message.attachments.is_empty() {
        let images: Vec<roger_protocol::Attachment> = message
            .attachments
            .iter()
            .filter(|a| a.is_image || a.mime.starts_with("image/"))
            .cloned()
            .collect();
        let mut att_row = wrapping_row(6.0);
        att_row.style = att_row.style.w_full();
        for attachment in &message.attachments {
            let att_id = format!("card-msg-{}-att-{}", message.id, attachment.id);
            if let Some(index) = images.iter().position(|img| img.id == attachment.id) {
                let thumb = roger_core::Size::new(64.0, 48.0);
                att_row = att_row.child(
                    Element::image(attachment.url.clone(), thumb, roger_core::ObjectFit::Cover)
                        .with_test_id(att_id)
                        .with_role(Role::Button)
                        .with_label(format!("Preview {}", attachment.original_name))
                        .with_tooltip(attachment.original_name.clone())
                        .with_style(LayoutStyle::default().w(64.0).h(48.0).shrink(0.0))
                        .with_radius(tokens.radius_sm)
                        .with_focusable(true)
                        .with_cursor(CursorKind::Pointer)
                        .with_action(
                            roger_core::ShellAction::OpenLightbox {
                                images: images.clone(),
                                index,
                            }
                            .into(),
                        ),
                );
            } else {
                att_row = att_row.child(
                    Element::row(Role::Region)
                        .with_test_id(att_id)
                        .with_style(
                            LayoutStyle::row()
                                .gap(5.0)
                                .px(7.0)
                                .py(3.0)
                                .min_w(0.0)
                                .max_w_full()
                                .shrink(1.0)
                                .align(Align::Center),
                        )
                        .with_background(tokens.bg_chat)
                        .with_border(Border::new(1.0, tokens.border_subtle))
                        .with_radius(tokens.radius_sm)
                        .child(Element::icon(IconKind::Paperclip, tokens.text_muted, 11.0))
                        .child(
                            text_line(
                                attachment.original_name.clone(),
                                tokens.size_2xs,
                                tokens.text_secondary,
                            )
                            .ellipsis(),
                        ),
                );
            }
        }
        column = column.child(att_row);
    }
    if !message.content.is_empty() {
        let key = format!("msg-{}", message.id);
        let view = ctx.state.features.documents.view(&key);
        let events = |event: MdEvent| {
            Some(
                DocumentsAction::Event {
                    document: key.clone(),
                    task_id: Some(task.id.clone()),
                    chat_id: None,
                    event,
                }
                .into(),
            )
        };
        let marks = crate::features::status_chips::status_marks(ctx);
        let markdown = MarkdownView {
            statuses: Some(&marks),
            events: Some(&events),
            state: Some(&view),
            size: tokens.size_base,
            line_height: 1.6,
            ..MarkdownView::new(&key)
        };
        column = column.child(markdown.view(&message.content, tokens));
    }
    column
}
