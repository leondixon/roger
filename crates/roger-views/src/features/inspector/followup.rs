use crate::features::artifacts::attachments::attachments;
use crate::features::composer::{composer, Composer, Stop};
use crate::features::widgets::{icon_button, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, Edges, FontWeight, IconKind, InspectorAction, InspectorTab, Role, Shadow,
    ThemeMode, UiAction,
};
use roger_kit::{badge, label, scroll_area, text_field, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{Attachment, OrchQueuedMessage, OrchTask, OrchTaskStatus};
use roger_state::features::inspector::QUEUED_EDIT_FIELD;

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let outer = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(12.0, 20.0, 18.0, 20.0))
                .align(Align::Center),
        )
        .with_background(tokens.bg_chat);
    if ctx.state.inspector_tab == InspectorTab::Run {
        return outer;
    }
    let mut inner = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().max_w(680.0).gap(8.0));
    if !task.queued_messages.is_empty() {
        inner = inner.child(queued_tray(ctx, task));
    }
    outer.child(inner.child(follow_up(ctx, task)))
}

fn follow_up(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let running = task.status.is_active();
    let label = format!("Follow up on {}", task.title);
    let shadow = match ctx.tokens.theme {
        ThemeMode::Dark => Shadow {
            offset_x: 0.0,
            offset_y: 14.0,
            blur: 38.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.42),
        },
        ThemeMode::Light => Shadow {
            offset_x: 0.0,
            offset_y: 10.0,
            blur: 28.0,
            spread: 0.0,
            color: Color::rgba(0.0, 0.0, 0.0, 0.12),
        },
    };
    composer(
        ctx,
        &Composer {
            field: "inspector-input",
            draft: &task.id,
            value: &ctx.state.inspector_input_text,
            placeholder: if running {
                "Queue a follow-up for when this turn finishes…"
            } else {
                "Steer or follow up on this thread…"
            },
            lines: 1..=8,
            submit: InspectorAction::SendFollowUp(task.id.clone()).into(),
            send_label: if running {
                "Queue follow-up"
            } else {
                "Send follow-up"
            },
            stop: running.then(|| Stop {
                label: "Stop turn",
                action: UiAction::StopActiveThread(task.id.clone()),
            }),
            catch_all: false,
        },
    )
    .with_label(label)
    .with_shadow(shadow)
}

fn queued_header(status: OrchTaskStatus, count: usize) -> &'static str {
    match status {
        OrchTaskStatus::Running if count > 1 => "Queued · sends together when turn finishes",
        OrchTaskStatus::Running => "Queued · sends when turn finishes",
        OrchTaskStatus::Shipping => "Queued · merging",
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => {
            "Queued · waiting on decision"
        }
        OrchTaskStatus::Paused => "Queued · paused",
        OrchTaskStatus::Failed => "Queued · held after error",
        OrchTaskStatus::Cancelled => "Queued · held on cancelled thread",
        _ => "Queued",
    }
}

fn queued_tray(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let messages = &task.queued_messages;
    let header = queued_header(task.status, messages.len());
    let parked = !matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::Shipping
    );
    let mut head = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
        .child(Element::icon(IconKind::Clock, tokens.text_muted, 12.0))
        .child(label(
            header,
            tokens.size_xs,
            FontWeight::SemiBold,
            tokens.text_muted,
        ));
    if messages.len() > 1 {
        head = head.child(badge(messages.len().to_string(), Tone::Muted, tokens));
    }
    head = head.child(roger_kit::spacer());
    if parked {
        head = head.child(small_button(
            ctx,
            "inspector-queued-send-now",
            "Send now",
            ButtonVariant::Secondary,
            Some(IconKind::Send),
            InspectorAction::SendQueuedNow(task.id.clone()).into(),
        ));
    }
    let editing = ctx.state.features.inspector.queued_edit.as_deref();
    Element::column(Role::Region)
        .with_test_id("inspector-queued")
        .with_label("Queued follow-up messages")
        .with_value(header)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .padding(Edges::xy(10.0, 8.0)),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(head)
        .child(queued_list(ctx, task, editing))
}

fn queued_list(ctx: &RenderCtx<'_>, task: &OrchTask, editing: Option<&str>) -> Element {
    let mut list = scroll_area(ctx.ui, "inspector-queued-list", ctx.tokens);
    list.style = LayoutStyle::column()
        .w_full()
        .max_h(184.0)
        .min_h(0.0)
        .gap(6.0)
        .clip();
    list.children(task.queued_messages.iter().map(|message| {
        if editing == Some(message.id.as_str()) {
            queued_editor(ctx, task)
        } else {
            queued_row(ctx, task, message)
        }
    }))
}

fn queued_row(ctx: &RenderCtx<'_>, task: &OrchTask, message: &OrchQueuedMessage) -> Element {
    let tokens = ctx.tokens;
    let mut words = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .grow(1.0)
            .shrink(1.0)
            .min_w(0.0)
            .gap(2.0),
    );
    words = words.child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(4.0).align(Align::Center))
            .child(Element::icon(IconKind::Clock, tokens.text_muted, 10.0))
            .child(label(
                "Queued",
                tokens.size_2xs,
                FontWeight::SemiBold,
                tokens.text_muted,
            )),
    );
    if !message.content.trim().is_empty() {
        words = words.child(wrapped(
            message.content.clone(),
            tokens.size_sm,
            tokens.text_primary,
        ));
    }
    let (images, files): (Vec<Attachment>, Vec<Attachment>) = message
        .attachments
        .iter()
        .cloned()
        .partition(|file| file.mime.starts_with("image/"));
    let previews = attachments(ctx, "inspector-queued-image", &images);
    if !images.is_empty() {
        let chips = previews.into_iter().zip(&images).map(|(chip, image)| {
            chip.with_label(format!("Preview {}", image.original_name))
        });
        words = words.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(6.0))
                .children(chips),
        );
    }
    for file in files {
        words = words.child(text_line(
            file.original_name,
            tokens.size_xs,
            tokens.text_muted,
        ));
    }
    Element::row(Role::ListItem)
        .with_test_id(format!("inspector-queued-{}", message.id))
        .with_label("Queued")
        .with_value(message.content.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .padding(Edges::xy(9.0, 7.0))
                .align(Align::Start),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::dashed(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .child(words)
        .child(icon_button(
            ctx,
            &format!("inspector-queued-edit-{}", message.id),
            "Edit queued message",
            IconKind::Edit,
            InspectorAction::EditQueued {
                task_id: task.id.clone(),
                message_id: message.id.clone(),
            }
            .into(),
        ))
        .child(icon_button(
            ctx,
            &format!("inspector-queued-delete-{}", message.id),
            "Cancel queued message",
            IconKind::X,
            InspectorAction::DeleteQueued {
                task_id: task.id.clone(),
                message_id: message.id.clone(),
            }
            .into(),
        ))
}

fn queued_editor(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let save = UiAction::from(InspectorAction::SaveQueuedEdit(task.id.clone()));
    let field = text_field(
        ctx.ui,
        QUEUED_EDIT_FIELD,
        FieldProps {
            value: Some(ctx.state.field_text(QUEUED_EDIT_FIELD)),
            placeholder: "Queued message",
            lines: 1..=6,
            on_submit: Some(save.clone()),
            ..Default::default()
        },
        tokens,
    )
    .with_label("Edit queued message");
    Element::column(Role::Region)
        .with_test_id("inspector-queued-editor")
        .with_style(LayoutStyle::column().w_full().gap(6.0).p(8.0))
        .with_background(tokens.bg_surface)
        .with_radius(tokens.radius_md)
        .on_escape(InspectorAction::CancelQueuedEdit.into())
        .child(field)
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::Center))
                .child(text_line(
                    "Enter to save · Shift+Enter for newline · Esc to cancel",
                    tokens.size_xs,
                    tokens.text_muted,
                ))
                .child(roger_kit::spacer())
                .child(small_button(
                    ctx,
                    "inspector-queued-cancel",
                    "Cancel",
                    ButtonVariant::Ghost,
                    None,
                    InspectorAction::CancelQueuedEdit.into(),
                ))
                .child(small_button(
                    ctx,
                    "inspector-queued-save",
                    "Save",
                    ButtonVariant::Primary,
                    None,
                    save,
                )),
        )
}
