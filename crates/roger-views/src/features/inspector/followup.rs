use super::activity::flexible;
use crate::features::widgets::{icon_button, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    ComposerAction, Edges, FontWeight, IconKind, InspectorAction, InspectorTab, Role, SubmitKey,
    UiAction,
};
use roger_kit::{badge, label, send_button, text_field, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchQueuedMessage, OrchTask, OrchTaskStatus};
use roger_state::features::composer::UploadState;
use roger_state::features::inspector::QUEUED_EDIT_FIELD;

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let mut column = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .w_full()
            .shrink(0.0)
            .gap(8.0)
            .padding(Edges::xy(16.0, 10.0)),
    );
    if ctx.state.inspector_tab == InspectorTab::Run {
        return column;
    }
    if !task.queued_messages.is_empty() {
        column = column.child(queued_tray(ctx, task));
    }
    column
        .child(composer(ctx, task))
        .with_background(tokens.bg_chat)
}

fn composer(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let running = task.status.is_active();
    let placeholder = if running {
        "Queue a follow-up for when this turn finishes…"
    } else {
        "Steer or follow up on this thread…"
    };
    let send_label = if running {
        "Queue follow-up"
    } else {
        "Send follow-up"
    };
    let attachments = state
        .features
        .composer
        .extras
        .get(&task.id)
        .map_or(&[][..], |extras| &extras.attachments);
    let can_send = !state.inspector_input_text.trim().is_empty()
        || attachments
            .iter()
            .any(|a| matches!(a.state, UploadState::Ready(_)));

    let send = UiAction::from(InspectorAction::SendFollowUp(task.id.clone()));
    let field = text_field(
        ctx.ui,
        "inspector-input",
        FieldProps {
            value: Some(&state.inspector_input_text),
            placeholder,
            size: 13.5,
            lines: 1..=6,
            submit_key: if state.send_with_cmd_enter {
                SubmitKey::CmdEnter
            } else {
                SubmitKey::Enter
            },
            on_submit: Some(send.clone()),
            ..Default::default()
        },
        tokens,
    )
    .with_label(format!("Follow up on {}", task.title));

    let mut chips = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .gap(6.0)
            .align(Align::Center),
    );
    for attachment in attachments {
        let note = match &attachment.state {
            UploadState::Uploading => " · uploading…".to_string(),
            UploadState::Failed(error) => format!(" · {error}"),
            UploadState::Ready(_) => String::new(),
        };
        let remove = format!("inspector-attachment-remove-{}", attachment.key);
        chips = chips
            .child(badge(
                format!("{}{note}", attachment.name),
                Tone::Muted,
                tokens,
            ))
            .child(icon_button(
                ctx,
                &remove,
                &format!("Remove {}", attachment.name),
                IconKind::X,
                ComposerAction::RemoveAttachment {
                    draft: task.id.clone(),
                    key: attachment.key.clone(),
                }
                .into(),
            ));
    }

    let mut bar = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().gap(8.0).align(Align::End))
        .child(icon_button(
            ctx,
            "inspector-attach",
            "Attach files",
            IconKind::Paperclip,
            ComposerAction::PickFiles {
                draft: task.id.clone(),
            }
            .into(),
        ))
        .child(flexible(field));
    if running {
        bar = bar.child(icon_button(
            ctx,
            "inspector-stop",
            "Stop turn",
            IconKind::Stop,
            UiAction::StopActiveThread(task.id.clone()),
        ));
    }
    bar = bar.child(
        send_button(
            "inspector-send",
            can_send,
            false,
            30.0,
            send,
            ctx.is_hovered("inspector-send"),
            tokens,
        )
        .with_label(send_label),
    );

    let mut pill = Element::column(Role::Region)
        .with_test_id("inspector-followup-pill")
        .with_label("Follow-up")
        .accepts_files()
        .with_style(LayoutStyle::column().w_full().gap(6.0).p(8.0))
        .with_background(tokens.bg_composer)
        .with_border(roger_core::Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg);
    if !attachments.is_empty() {
        pill = pill.child(chips);
    }
    pill.child(bar)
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
        .with_style(LayoutStyle::column().w_full().gap(6.0))
        .child(head)
        .children(messages.iter().map(|message| {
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
    if !message.content.trim().is_empty() {
        words = words.child(wrapped(
            message.content.clone(),
            tokens.size_sm,
            tokens.text_primary,
        ));
    }
    for attachment in &message.attachments {
        words = words.child(text_line(
            attachment.original_name.clone(),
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
                .p(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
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
