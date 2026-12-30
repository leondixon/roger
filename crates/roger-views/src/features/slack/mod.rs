use crate::features::composer::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Ease, Edges, FontKind, FontWeight, IconKind, NativeAction, Role,
    SettingsSection, SlackAction, SubmitKey, TextAlign, TextStyle, UiAction,
};
use roger_kit::{
    button, divider, label, paragraph, scroll_area, spacer, stick_to_end, text_field,
    ButtonVariant, FieldProps,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchTask, SlackCommand, SlackThread, SlackThreadMessage};
use roger_state::features::slack::{slack_fits_beside, SLACK_WATCH_FIELD};
use roger_state::fields::slack_reply_field;
use roger_state::logic::integrations::slack_threads::{
    find_new_slack_messages, format_slack_day, format_slack_time, is_thread_for_task,
    slack_author_name, sort_slack_threads, thread_kind_label, thread_name, total_slack_unread,
};
use roger_state::logic::threads::threads_hud::{format_thread_age, SLACK_PANEL_WIDTH};

fn clipped(text: &str, fits: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= fits {
        return line;
    }
    let kept: String = line.chars().take(fits.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

fn pill(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let unread = total_slack_unread(&ctx.state.slack_threads);
    let name = if unread > 0 {
        format!("Show Slack, {unread} new")
    } else {
        "Show Slack".to_string()
    };
    let hovered = ctx.is_hovered("slack-pill");
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let mut button = Element::row(Role::Button)
        .with_test_id("slack-pill")
        .with_label(name)
        .with_action(set_open(ctx, true))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip("Show Slack")
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(9.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .child(Element::icon(IconKind::MessageSquare, fg, 11.0))
        .child(label("Slack", 11.0, FontWeight::Medium, fg));
    if unread > 0 {
        button = button.child(label(
            format!("{unread} new"),
            10.5,
            FontWeight::SemiBold,
            tokens.accent_text,
        ));
    }
    button.child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 12.0))
}

fn line(text: &str, color: roger_core::Color) -> Element {
    Element::row(Role::Region)
        .with_label(text)
        .with_style(LayoutStyle::row().w_full().px(8.0).py(4.0).shrink(0.0))
        .child(paragraph(text, 11.0, color, 1.4))
}

fn alert(text: &str, color: roger_core::Color) -> Element {
    Element::row(Role::Alert)
        .with_label(text)
        .with_style(LayoutStyle::row().w_full().px(10.0).py(2.0).shrink(0.0))
        .child(paragraph(text, 11.0, color, 1.4))
}

fn notice(ctx: &RenderCtx<'_>, id: &str, error: &str, retry: UiAction) -> Element {
    let tokens = ctx.tokens;
    let (text, action) = if ctx.state.slack_needs_settings() {
        (
            "Settings",
            UiAction::OpenSettings(SettingsSection::Integrations),
        )
    } else {
        ("Retry", retry)
    };
    Element::column(Role::Alert)
        .with_label(error)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .p(10.0)
                .gap(6.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .child(paragraph(error, 11.0, tokens.danger, 1.4))
        .child(button(
            id,
            text,
            ButtonVariant::Secondary,
            None,
            action,
            ctx.is_hovered(id),
            ctx.is_focused(id),
            tokens,
        ))
}

fn collapse_button(ctx: &RenderCtx<'_>) -> Element {
    icon_button(
        ctx,
        "slack-panel-close",
        "Collapse Slack",
        IconKind::ChevronDown,
        24.0,
        set_open(ctx, false),
    )
    .with_tooltip("Collapse Slack")
}

fn header(list_mode: bool) -> Element {
    let padding = if list_mode {
        Edges::new(6.0, 8.0, 6.0, 12.0)
    } else {
        Edges::xy(8.0, 6.0)
    };
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .min_h(43.0)
            .padding(padding)
            .gap(2.0)
            .align(Align::Center)
            .shrink(0.0),
    )
}

fn watch_field_box(ctx: &RenderCtx<'_>, id: &str, field: Element) -> Element {
    let tokens = ctx.tokens;
    let border = if ctx.is_focused(id) {
        tokens.focus_ring
    } else {
        tokens.border_subtle
    };
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .h(28.0)
                .px(10.0)
                .justify(Justify::Center),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(field)
}

fn composer_box(ctx: &RenderCtx<'_>, id: &str, field: Element, send: Element) -> Element {
    let tokens = ctx.tokens;
    let border = if ctx.is_focused(id) {
        tokens.border_strong
    } else {
        Color::TRANSPARENT
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::new(5.0, 5.0, 5.0, 11.0))
                .gap(6.0)
                .align(Align::End)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .py(4.0),
                )
                .child(field),
        )
        .child(send)
}

fn row_text(text: impl Into<String>, size: f32, weight: FontWeight, color: Color) -> Element {
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height: 1.45,
            color,
            align: TextAlign::Left,
            wrap: false,
        },
    )
}

fn row(ctx: &RenderCtx<'_>, thread: &SlackThread, card_open: bool) -> Element {
    let tokens = ctx.tokens;
    let id = format!("slack-row-{}", thread.id);
    let unread = thread.unread_count > 0;
    let name = thread_name(&thread.channel_label, thread.channel_kind);
    let status = if unread {
        format!("{} new", thread.unread_count)
    } else if thread.last_reply_at.is_none() {
        "No reply".to_string()
    } else {
        String::new()
    };
    let age = format_thread_age(
        &OrchTask {
            updated_at: thread
                .last_reply_at
                .clone()
                .unwrap_or_else(|| thread.updated_at.clone()),
            created_at: thread.created_at.clone(),
            ..Default::default()
        },
        ctx.state.now_ms,
    );
    let weight = if unread {
        FontWeight::SemiBold
    } else {
        FontWeight::Medium
    };
    let mut text = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(1.0)
                .clip(),
        )
        .child(row_text(&name, 12.0, weight, tokens.text_primary).ellipsis())
        .child(row_text(&thread.subject, 11.0, FontWeight::Regular, tokens.text_secondary).ellipsis());
    if thread.work_key.is_some() || card_open {
        let mut meta_row = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .align(Align::Center)
                .clip(),
        );
        if let Some(key) = thread.work_key.as_deref() {
            meta_row =
                meta_row.child(row_text(key, 11.0, FontWeight::Regular, tokens.accent_text).ellipsis());
            if card_open {
                meta_row = meta_row.child(
                    row_text("· Card open", 11.0, FontWeight::Regular, tokens.text_muted)
                        .with_style(LayoutStyle::default().shrink(0.0)),
                );
            }
        } else if card_open {
            meta_row = meta_row.child(
                row_text("Card open", 11.0, FontWeight::Regular, tokens.text_muted)
                    .with_style(LayoutStyle::default().shrink(0.0)),
            );
        }
        text = text.child(meta_row);
    }
    let mut end = Element::column(Role::Region)
        .with_style(LayoutStyle::column().align(Align::End).shrink(0.0));
    if !status.is_empty() {
        end = end.child(row_text(
            status.clone(),
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    end = end.child(row_text(
        age.clone(),
        11.0,
        FontWeight::Regular,
        tokens.text_muted,
    ));
    let dot = Element::container(Role::Region)
        .with_style(
            LayoutStyle::default()
                .w(6.0)
                .h(6.0)
                .margin(Edges::new(6.0, 0.0, 0.0, 0.0))
                .shrink(0.0),
        )
        .with_background(if unread {
            tokens.unread_dot
        } else {
            Color::TRANSPARENT
        })
        .with_radius(3.0);
    let mut item = Element::row(Role::Button)
        .with_label(format!("{name}, {}, {status} {age}", thread.subject))
        .with_action(SlackAction::Open(thread.id.clone()).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .p(8.0)
                .gap(9.0)
                .align(Align::Start)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_md);
    if card_open || ctx.is_hovered(&id) || ctx.is_focused(&id) {
        item = item.with_background(tokens.sidebar_row_hover);
    }
    item.with_test_id(id).child(dot).child(text).child(end)
}

fn list(ctx: &RenderCtx<'_>, mut panel: Element) -> Element {
    let tokens = ctx.tokens;
    let slack = &ctx.state.features.slack;
    let count = ctx.state.slack_threads.len();
    let mut head = header(true).child(row_text(
        "Slack",
        12.0,
        FontWeight::SemiBold,
        tokens.text_primary,
    ));
    if count > 0 {
        head = head.child(
            row_text(count.to_string(), 11.0, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().margin(Edges::new(0.0, 0.0, 0.0, 5.0)).shrink(0.0)),
        );
    }
    head = head
        .child(spacer())
        .child(
            icon_button(
                ctx,
                "slack-panel-add",
                "Watch a Slack thread",
                IconKind::Plus,
                24.0,
                SlackAction::ToggleWatch.into(),
            )
            .with_tooltip("Watch a Slack thread")
            .with_selected(slack.watch_open),
        )
        .child(collapse_button(ctx));
    panel = panel.child(head).child(divider(tokens));
    if slack.watch_open {
        let link = ctx.state.field_text(SLACK_WATCH_FIELD);
        let watch: UiAction = SlackAction::Watch(link.to_string()).into();
        let busy = ctx.state.is_loading(SlackCommand::Watch {
            url: link.trim().to_string(),
        });
        let field = text_field(
            ctx.ui,
            SLACK_WATCH_FIELD,
            FieldProps {
                value: Some(link),
                placeholder: "Paste a Slack link",
                size: tokens.size_sm,
                on_submit: Some(watch.clone()),
                ..Default::default()
            },
            tokens,
        )
        .with_label("Slack link");
        let submit = "slack-watch-submit";
        panel = panel.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .px(10.0)
                        .py(8.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(watch_field_box(ctx, SLACK_WATCH_FIELD, field))
                .child(
                    button(
                        submit,
                        "Watch",
                        ButtonVariant::Secondary,
                        None,
                        watch,
                        ctx.is_hovered(submit),
                        ctx.is_focused(submit),
                        tokens,
                    )
                    .with_disabled(busy || link.trim().is_empty()),
                ),
        );
        if let Some(error) = &slack.watch_error {
            panel = panel.child(alert(error, tokens.danger));
        }
    }
    let mut body = scroll_area(ctx.ui, "slack-list", tokens)
        .with_role(Role::List)
        .with_label("Slack threads")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .p(5.0)
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        );
    if let Some(error) = &slack.list_error {
        body = body.child(notice(
            ctx,
            "slack-list-retry",
            error,
            UiAction::Run(Box::new(SlackCommand::Threads {}.into())),
        ));
    }
    if count == 0 && slack.list_error.is_none() {
        if slack.loaded {
            body = body.child(line("No Slack threads yet", tokens.text_muted));
        } else {
            body = body.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).p(8.0))
                    .child(Element::icon(IconKind::Loader2, tokens.text_muted, 12.0))
                    .child(label(
                        "Loading Slack threads",
                        11.5,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )),
            );
        }
    }
    let active = ctx
        .state
        .selected_deck_card()
        .and_then(|card| ctx.state.task_by_id(&card.task_id));
    body = body.children(
        sort_slack_threads(&ctx.state.slack_threads, active)
            .into_iter()
            .map(|thread| {
                let card_open = active.is_some_and(|task| is_thread_for_task(thread, task));
                row(ctx, thread, card_open)
            }),
    );
    panel.child(body)
}

fn message(
    ctx: &RenderCtx<'_>,
    thread: &SlackThread,
    message: &SlackThreadMessage,
    ticked: bool,
    picking: bool,
) -> Element {
    let tokens = ctx.tokens;
    let ts = &message.message.ts;
    let author = slack_author_name(message, thread);
    let time = format_slack_time(ts, ctx.state.utc_offset_minutes);
    let msg_id = format!("slack-msg-{ts}");
    let tick_id = format!("slack-tick-{ts}");
    let show_tick =
        picking || ticked || ctx.is_hovered(&msg_id) || ctx.is_hovered(&tick_id) || ctx.is_focused(&tick_id);
    let tick_key = format!("slack-tick:{ts}");
    let tick_target = if show_tick { 1.0 } else { 0.0 };
    let tick_opacity = ctx.ui.motion.value(&tick_key, tick_target);
    let tick_border = if ctx.is_focused(&tick_id) {
        tokens.accent_border
    } else if ticked {
        tokens.accent_color
    } else {
        tokens.border_medium
    };
    let mut tick = Element::row(Role::ListItem)
        .with_label(format!("Select message from {author} at {time}"))
        .with_checked(Some(ticked))
        .with_action(
            SlackAction::ToggleTick {
                id: thread.id.clone(),
                ts: ts.clone(),
            }
            .into(),
        )
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w(13.0)
                .h(13.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, tick_border))
        .with_radius(3.0)
        .with_test_id(tick_id)
        .with_motion(tick_key, tick_target, tick_target, 100, Ease::Out)
        .with_effects(tick_opacity, 0.0, 0.0);
    if ticked {
        tick = tick
            .with_background(tokens.accent_color)
            .child(Element::icon(IconKind::Check, tokens.text_on_accent, 9.0));
    }
    let mut block = Element::column(Role::Region)
        .with_test_id(msg_id)
        .with_label(format!("{author} at {time}"))
        .with_style(LayoutStyle::column().w_full().gap(3.0).shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center),
                )
                .child(
                    label(author, 11.5, FontWeight::SemiBold, tokens.text_primary).ellipsis(),
                )
                .child(
                    label(time.clone(), 10.0, FontWeight::Regular, tokens.text_muted)
                        .with_style(LayoutStyle::default().shrink(0.0)),
                )
                .child(spacer())
                .child(tick),
        );
    if !message.message.text.is_empty() {
        block = block.child(paragraph(
            message.message.text.clone(),
            11.5,
            tokens.text_primary,
            1.45,
        ));
    }
    if message.has_files {
        block = block.child(label(
            "Has a file. Open in Slack",
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    block
}

fn divider_line(text: String, color: Color, rule: Option<Color>) -> Element {
    let mut row = Element::row(Role::Separator)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        );
    if let Some(line_color) = rule {
        let bar = || {
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().grow(1.0).h(1.0))
                .with_background(line_color)
        };
        row = row
            .child(bar())
            .child(label(text, 10.0, FontWeight::Medium, color))
            .child(bar());
    } else {
        row = row.child(label(text, 10.0, FontWeight::Medium, color));
    }
    row
}

fn conversation(ctx: &RenderCtx<'_>, thread: &SlackThread) -> Element {
    let tokens = ctx.tokens;
    let slack = &ctx.state.features.slack;
    let offset = ctx.state.utc_offset_minutes;
    let messages = slack.conversations.get(&thread.id);
    let error = slack.errors.get(&thread.id);
    let mut body = scroll_area(ctx.ui, "slack-messages", tokens)
        .with_role(Role::List)
        .with_label("Messages")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .px(12.0)
                .py(10.0)
                .gap(11.0)
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        );
    body = stick_to_end(body, ctx.ui, thread.id.clone());
    if let Some(error) = error {
        body = body.child(notice(
            ctx,
            "slack-messages-retry",
            error,
            SlackAction::Retry(thread.id.clone()).into(),
        ));
    }
    let Some(messages) = messages else {
        if error.is_none() {
            body = body.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).p(8.0))
                    .child(Element::icon(IconKind::Loader2, tokens.text_muted, 12.0))
                    .child(label(
                        "Loading messages",
                        11.5,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )),
            );
        }
        return body;
    };
    if messages.is_empty() {
        return body.child(line("No messages", tokens.text_muted));
    }
    let fresh = find_new_slack_messages(messages, slack.divider_ts.as_deref());
    let ticked = slack.ticked.get(&thread.id);
    let picking = ticked.is_some_and(|set| !set.is_empty());
    // why: today's messages need no date above them.
    let mut day = format_slack_day(&(ctx.state.now_ms / 1_000).to_string(), offset);
    for item in messages {
        let ts = &item.message.ts;
        let its_day = format_slack_day(ts, offset);
        if its_day != day {
            body = body.child(divider_line(its_day.clone(), tokens.text_muted, None));
            day = its_day;
        }
        if let Some(fresh) = fresh.filter(|fresh| fresh.first_ts == ts) {
            body = body.child(divider_line(
                format!("{} new", fresh.count),
                tokens.accent_text,
                Some(tokens.accent_border),
            ));
        }
        let is_ticked = ticked.is_some_and(|ticked| ticked.contains(ts));
        body = body.child(message(ctx, thread, item, is_ticked, picking));
    }
    body
}

fn footer(ctx: &RenderCtx<'_>, thread: &SlackThread, name: &str) -> Element {
    let tokens = ctx.tokens;
    let slack = &ctx.state.features.slack;
    let id = &thread.id;
    let mut foot = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .px(10.0)
                .py(8.0)
                .gap(6.0)
                .shrink(0.0),
        )
        .child(divider(tokens));
    if let Some(error) = slack.add_errors.get(id) {
        foot = foot.child(alert(error, tokens.danger));
    }
    if let Some(offer) = ctx.state.slack_add_offer(id) {
        let button_id = "slack-add";
        let busy = ctx.state.is_adding_from_slack(id);
        let enabled = offer.add.is_some() && !busy;
        let action = offer
            .add
            .map_or(UiAction::ToggleSlackPanel, |(target, done)| {
                SlackAction::Add {
                    id: id.clone(),
                    target,
                    done,
                }
                .into()
            });
        let mut add = button(
            button_id,
            &offer.label,
            ButtonVariant::Secondary,
            None,
            action,
            ctx.is_hovered(button_id),
            ctx.is_focused(button_id),
            tokens,
        )
        .with_disabled(!enabled);
        add.style = add.style.w_full().max_w_full().min_w(0.0);
        if let Some(reason) = offer.reason {
            add = add.with_tooltip(reason);
        }
        foot = foot.child(add);
        if let Some(reason) = offer.reason {
            foot = foot.child(paragraph(reason, 10.5, tokens.text_muted, 1.35));
        }
    } else if let Some(added) = slack.added.get(id) {
        foot = foot.child(
            Element::row(Role::Region)
                .with_label(added.clone())
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(6.0)
                        .align(Align::Center),
                )
                .child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                        .with_background(tokens.success)
                        .with_radius(3.0),
                )
                .child(
                    paragraph(added.clone(), 10.5, tokens.text_secondary, 1.35)
                        .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
                ),
        );
    }
    if let Some(error) = slack.send_errors.get(id) {
        foot = foot.child(alert(error, tokens.danger));
    }
    let field_id = slack_reply_field(id);
    let draft = slack.drafts.get(id).map_or("", String::as_str);
    let sending = ctx.state.is_loading(SlackCommand::Reply {
        id: id.clone(),
        text: draft.trim().to_string(),
    });
    let placeholder = format!("Reply to {name}…");
    let send: UiAction = SlackAction::Send(id.clone()).into();
    let field = text_field(
        ctx.ui,
        &field_id,
        FieldProps {
            value: Some(draft),
            placeholder: &placeholder,
            size: tokens.size_sm,
            lines: 1..=5,
            submit_key: SubmitKey::Enter,
            on_submit: (!sending).then(|| send.clone()),
            spellcheck: true,
            ..Default::default()
        },
        tokens,
    )
    .with_disabled(sending)
    .with_label(format!("Reply to {name}"));
    let send_btn = icon_button(
        ctx,
        "slack-send",
        "Send reply",
        if sending {
            IconKind::Loader2
        } else {
            IconKind::ArrowUp
        },
        28.0,
        send,
    )
    .with_background(tokens.bg_surface_hover)
    .with_disabled(sending || draft.trim().is_empty());
    foot.child(composer_box(ctx, &field_id, field, send_btn))
}

fn thread_view(ctx: &RenderCtx<'_>, thread: &SlackThread, mut panel: Element) -> Element {
    let tokens = ctx.tokens;
    let name = thread_name(&thread.channel_label, thread.channel_kind);
    let kind = thread_kind_label(thread.channel_kind);
    let said = &ctx.state.features.slack.announcement;
    if !said.is_empty() {
        panel = panel.child(
            Element::row(Role::Status)
                .with_test_id("slack-announcement")
                .with_label(said.clone()),
        );
    }
    let mut head_meta = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .align(Align::Center)
                .clip(),
        )
        .child(
            label(kind, 10.0, FontWeight::Regular, tokens.text_muted)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
    if let Some(key) = thread.work_key.as_deref() {
        head_meta = head_meta
            .child(
                label("·", 10.0, FontWeight::Regular, tokens.text_muted)
                    .with_style(LayoutStyle::default().shrink(0.0)),
            )
            .child(label(key, 10.0, FontWeight::Regular, tokens.accent_text).ellipsis());
    }
    let mut head = header(false)
        .child(icon_button(
            ctx,
            "slack-back",
            "All Slack threads",
            IconKind::ArrowLeft,
            24.0,
            SlackAction::Back.into(),
        ))
        .child(
            Element::column(Role::Heading)
                .with_label(name.clone())
                .with_tooltip(name.clone())
                .with_style(
                    LayoutStyle::column()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .px(4.0)
                        .clip(),
                )
                .child(label(
                    clipped(&name, 28),
                    12.0,
                    FontWeight::SemiBold,
                    tokens.text_primary,
                ))
                .child(head_meta),
        );
    if let Some(permalink) = &thread.permalink {
        head = head.child(
            icon_button(
                ctx,
                "slack-open",
                "Open in Slack",
                IconKind::ExternalLink,
                24.0,
                UiAction::Native(NativeAction::OpenExternal(permalink.clone())),
            )
            .with_tooltip("Open in Slack"),
        );
    }
    head = head
        .child(
            icon_button(
                ctx,
                "slack-unwatch",
                "Stop watching",
                IconKind::EyeOff,
                24.0,
                SlackAction::StopWatching(thread.id.clone()).into(),
            )
            .with_tooltip("Stop watching")
            .with_disabled(ctx.state.is_loading(SlackCommand::Unwatch {
                id: thread.id.clone(),
            })),
        )
        .child(collapse_button(ctx));
    panel = panel.child(head).child(divider(tokens));
    if let Some(error) = &ctx.state.features.slack.stop_error {
        panel = panel.child(alert(error, tokens.danger));
    }
    panel
        .child(conversation(ctx, thread))
        .child(footer(ctx, thread, &name))
}

pub(crate) fn panel(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let overlay = !beside(ctx);
    let mut panel = Element::column(Role::Region)
        .with_test_id("slack-panel")
        .with_label("Slack")
        .with_style(
            LayoutStyle::column()
                .w(SLACK_PANEL_WIDTH)
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_lg);
    if overlay {
        panel = panel
            .with_shadow(roger_core::Shadow {
                offset_x: 0.0,
                offset_y: 10.0,
                blur: 28.0,
                spread: 0.0,
                color: tokens.shadow_pop,
            })
            .on_escape(set_open(ctx, false));
    }
    let open = ctx.state.features.slack.open.as_deref();
    match open.and_then(|id| ctx.state.slack_thread(id)) {
        Some(thread) => thread_view(ctx, thread, panel),
        None => list(ctx, panel),
    }
}

fn beside(ctx: &RenderCtx<'_>) -> bool {
    slack_fits_beside(ctx.viewport.width, ctx.viewport.height)
}

fn set_open(ctx: &RenderCtx<'_>, open: bool) -> UiAction {
    if beside(ctx) {
        SlackAction::SetPaneCollapsed(!open).into()
    } else {
        UiAction::ToggleSlackPanel
    }
}

pub fn is_open(ctx: &RenderCtx<'_>) -> bool {
    ctx.state.slack_panel_shown(beside(ctx)) && ctx.state.slack_configured()
}

pub fn is_inline_open(ctx: &RenderCtx<'_>) -> bool {
    is_open(ctx) && beside(ctx)
}

pub fn section(ctx: &RenderCtx<'_>) -> Option<Element> {
    if !ctx.state.slack_configured() {
        return None;
    }
    if is_open(ctx) {
        return Some(panel(ctx));
    }
    Some(pill(ctx))
}
