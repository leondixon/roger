use crate::features::artifacts::attachments::attachments;
use crate::features::cards::note_composer_with_submit;
use crate::features::composer::{composer, Composer, Stop};
use crate::features::widgets::text_line;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, InspectorAction,
    InspectorTab, Role, Shadow, SubmitKey, TextAlign, TextStyle, ThemeMode, UiAction,
};
use roger_kit::{
    badge, label, paragraph, scroll_area, split_wrapping_row, wrapping_row, ButtonVariant, Tone,
};
use roger_layout::{Align, Element, ElementKind, Justify, LayoutStyle};
use roger_protocol::{Attachment, OrchQueuedMessage, OrchTask, OrchTaskStatus};
use roger_state::features::inspector::{queued_edit_draft, QUEUED_EDIT_FIELD};
use roger_state::logic::threads::threads_hud::testing_before_merge;

pub(crate) fn style_followup_stop(el: &mut Element, stop_id: &str, hovered: bool, danger: Color) {
    if el.test_id.as_deref() == Some(stop_id) {
        let fill = if hovered {
            Color::rgba(
                (danger.r * 1.08).min(1.0),
                (danger.g * 1.08).min(1.0),
                (danger.b * 1.08).min(1.0),
                danger.a,
            )
        } else {
            danger
        };
        el.background = Some(fill);
        for child in &mut el.children {
            if let ElementKind::Icon { color, size, .. } = &mut child.kind {
                *color = Color::WHITE;
                *size = 12.0;
            }
        }
        return;
    }
    for child in &mut el.children {
        style_followup_stop(child, stop_id, hovered, danger);
    }
}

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
    if ctx.state.inspector_tab == InspectorTab::Run
        && ctx.state.features.inspector.open_file.is_none()
    {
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
    let running = task.status == OrchTaskStatus::Running;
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
    let mut el = composer(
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
                label: "Stop thread",
                action: UiAction::StopActiveThread(task.id.clone()),
            }),
            catch_all: false,
        },
    )
    .with_label(label)
    .with_shadow(shadow);
    if running {
        style_followup_stop(
            &mut el,
            "inspector-stop",
            ctx.is_hovered("inspector-stop"),
            ctx.tokens.danger,
        );
    }
    el
}

pub(crate) fn xs_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    variant: ButtonVariant,
    icon: Option<(IconKind, f32)>,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let (bg, base_border, fg) = match variant {
        ButtonVariant::Primary => (
            if hovered {
                tokens.accent_hover
            } else {
                tokens.accent_color
            },
            Color::TRANSPARENT,
            tokens.text_on_accent,
        ),
        ButtonVariant::Secondary => (
            if hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            },
            if hovered {
                tokens.border_strong
            } else {
                tokens.border_medium
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
        ),
        ButtonVariant::Ghost => (
            if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            Color::TRANSPARENT,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_secondary
            },
        ),
        ButtonVariant::Danger => (
            if hovered {
                tokens.danger_fill_hover
            } else {
                tokens.danger_fill
            },
            Color::TRANSPARENT,
            Color::WHITE,
        ),
    };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_border(Border::new(
            1.0,
            if focused { tokens.focus_ring } else { base_border },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer);
    if let Some((kind, size)) = icon {
        el = el.child(Element::icon(kind, fg, size));
    }
    el.child(Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size: tokens.size_xs,
            weight: FontWeight::Medium,
            line_height: 14.0 / 11.0,
            color: fg,
            align: TextAlign::Left,
            wrap: false,
        },
    ))
}

fn queued_icon_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    name: &str,
    icon: IconKind,
    danger: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let danger_soft = match tokens.theme {
        ThemeMode::Dark => tokens.danger.with_alpha(0.14),
        ThemeMode::Light => tokens.danger.with_alpha(0.09),
    };
    let (bg, fg) = if hovered {
        if danger {
            (danger_soft, tokens.danger)
        } else {
            (tokens.bg_surface_hover, tokens.text_primary)
        }
    } else {
        (Color::TRANSPARENT, tokens.text_secondary)
    };
    Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(name)
        .with_tooltip(name)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .shrink(0.0)
                .align(Align::Center)
                .justify(Justify::Center),
        )
        .with_background(bg)
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(action)
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(icon, fg, 12.0))
}

fn queued_header(task: &OrchTask) -> &'static str {
    let count = task.queued_messages.len();
    match task.status {
        OrchTaskStatus::Running if count > 1 => "Queued · sends together when turn finishes",
        OrchTaskStatus::Running => "Queued · sends when turn finishes",
        OrchTaskStatus::Shipping if testing_before_merge(task).is_some() => {
            "Queued · testing before merge"
        }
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

pub(crate) fn queued_tray(ctx: &RenderCtx<'_>, task: &OrchTask) -> Element {
    let tokens = ctx.tokens;
    let messages = &task.queued_messages;
    let header = queued_header(task);
    let parked = !matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::Shipping
    );
    let mut left = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(1.0),
        )
        .child(Element::icon(IconKind::Clock, tokens.text_muted, 12.0))
        .child(
            label(
                header,
                tokens.size_xs,
                FontWeight::Medium,
                tokens.text_muted,
            )
            .ellipsis(),
        );
    if messages.len() > 1 {
        left = left.child(badge(messages.len().to_string(), Tone::Muted, tokens));
    }
    let mut head = split_wrapping_row(6.0).child(left);
    head.style = head.style.min_h(22.0);
    if parked {
        head = head.child(xs_button(
            ctx,
            "inspector-queued-send-now",
            "Send now",
            ButtonVariant::Secondary,
            Some((IconKind::Send, 11.0)),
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
            queued_editor(ctx, task, &message.id)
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
            .gap(5.0),
    );
    words = words.child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(4.0).align(Align::Center))
            .child(Element::icon(IconKind::Clock, tokens.text_muted, 10.0))
            .child(Element::text(
                "Queued",
                TextStyle {
                    font: FontKind::Sans,
                    size: tokens.size_2xs,
                    weight: FontWeight::SemiBold,
                    line_height: 1.45,
                    color: tokens.text_muted,
                    align: TextAlign::Left,
                    wrap: false,
                },
            )),
    );
    if !message.content.trim().is_empty() {
        words = words.child(paragraph(
            message.content.clone(),
            tokens.size_sm,
            tokens.text_secondary,
            1.42,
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
                .with_style(LayoutStyle::row().w_full().gap(5.0).wrapping().min_w(0.0))
                .children(chips),
        );
    }
    for file in files {
        words = words.child(
            text_line(file.original_name, tokens.size_xs, tokens.text_muted).ellipsis(),
        );
    }
    let actions = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(2.0).align(Align::Center).shrink(0.0))
        .child(queued_icon_button(
            ctx,
            &format!("inspector-queued-edit-{}", message.id),
            "Edit queued message",
            IconKind::Edit,
            false,
            InspectorAction::EditQueued {
                task_id: task.id.clone(),
                message_id: message.id.clone(),
            }
            .into(),
        ))
        .child(queued_icon_button(
            ctx,
            &format!("inspector-queued-delete-{}", message.id),
            "Cancel queued message",
            IconKind::X,
            true,
            InspectorAction::DeleteQueued {
                task_id: task.id.clone(),
                message_id: message.id.clone(),
            }
            .into(),
        ));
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
        .child(actions)
}

fn queued_editor(ctx: &RenderCtx<'_>, task: &OrchTask, message_id: &str) -> Element {
    let tokens = ctx.tokens;
    let save = UiAction::from(InspectorAction::SaveQueuedEdit(task.id.clone()));
    let draft = queued_edit_draft(message_id);
    let value = ctx.state.field_text(QUEUED_EDIT_FIELD);
    let has_files = !ctx.state.ready_attachments(&draft).is_empty();
    let uploading = ctx.state.is_uploading(&draft);
    let can_save = !uploading && (!value.trim().is_empty() || has_files);
    let props = Composer {
        field: QUEUED_EDIT_FIELD,
        draft: &draft,
        value,
        placeholder: "Queued message",
        lines: 1..=6,
        submit: save.clone(),
        send_label: "Save",
        stop: None,
        catch_all: false,
    };
    let composer_el = note_composer_with_submit(ctx, &props, false, Some(SubmitKey::Enter))
        .with_label("Edit queued message");
    Element::column(Role::Region)
        .with_test_id("inspector-queued-editor")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(7.0)
                .padding(Edges::xy(9.0, 7.0)),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.accent_border))
        .with_radius(tokens.radius_md)
        .on_escape(InspectorAction::CancelQueuedEdit.into())
        .child(composer_el)
        .child(
            split_wrapping_row(6.0)
                .child(
                    text_line(
                        "Enter to save · Shift+Enter for newline · Esc to cancel",
                        tokens.size_2xs,
                        tokens.text_muted,
                    )
                    .ellipsis(),
                )
                .child(
                    wrapping_row(5.0)
                        .child(xs_button(
                            ctx,
                            "inspector-queued-cancel",
                            "Cancel",
                            ButtonVariant::Ghost,
                            None,
                            InspectorAction::CancelQueuedEdit.into(),
                        ))
                        .child(
                            xs_button(
                                ctx,
                                "inspector-queued-save",
                                "Save",
                                ButtonVariant::Primary,
                                None,
                                save,
                            )
                            .with_disabled(!can_save),
                        ),
                ),
        )
}
