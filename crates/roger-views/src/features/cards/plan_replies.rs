use super::plan_side_chats::{shown_side_chat, side_chat_pane};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, DocumentsAction, FontWeight, IconKind, Role, SubmitKey, UiAction,
};
use roger_kit::{
    button, chip_toggle, divider, label, mono_line, paragraph, rich::MarkdownView, scroll_area,
    spacer, text_field, ButtonVariant, FieldProps,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchDecision, OrchPlanEdit, OrchPlanReply, PlanCommand};
use roger_state::fields::plan_reply_field;
use roger_state::logic::plan::plan_side_chats::side_chats_for_decision;

fn open_replies<'a>(ctx: &'a RenderCtx<'a>, decision_id: &'a str) -> Vec<&'a OrchPlanReply> {
    ctx.state
        .plan_replies_for(decision_id)
        .filter(|reply| reply.kind == "reply" && reply.status == "open")
        .collect()
}

fn applied_count(ctx: &RenderCtx<'_>, decision_id: &str) -> usize {
    ctx.state
        .plan_replies_for(decision_id)
        .filter(|reply| reply.kind == "reply" && reply.status == "applied")
        .count()
}

fn waiting_text(applied: usize) -> Option<String> {
    let changes = if applied == 1 { "change" } else { "changes" };
    (applied > 0).then(|| format!("{applied} {changes} waiting"))
}

fn status_line(open: usize, total: usize, applied: usize, has_change: bool) -> String {
    let waiting = waiting_text(applied);
    let prefix = waiting
        .as_ref()
        .map_or_else(String::new, |text| format!("{text}. "));
    if open <= 1 {
        let outcome = if waiting.is_some() {
            "Finishing this updates the plan."
        } else if has_change {
            "Applying this updates the plan."
        } else {
            "Dismissing this leaves the plan as it is."
        };
        return format!("{prefix}{outcome}");
    }
    let scope = if open == total { "all" } else { "the last" };
    format!("{prefix}The plan updates once {scope} {open} replies are finished.")
}

fn shown_reply<'a>(ctx: &'a RenderCtx<'a>, decision_id: &'a str) -> Option<&'a OrchPlanReply> {
    let shown = ctx.state.features.cards.open_plan_reply.get(decision_id)?;
    open_replies(ctx, decision_id)
        .into_iter()
        .find(|reply| reply.id == *shown)
}

pub fn plan_reply_strip<'a>(ctx: &'a RenderCtx<'a>, decision: &'a OrchDecision) -> Option<Element> {
    let tokens = ctx.tokens;
    let replies = open_replies(ctx, &decision.id);
    let side_chats =
        side_chats_for_decision(&ctx.state.features.chats.plan_side_chats, &decision.id);
    if replies.is_empty() && side_chats.is_empty() {
        return None;
    }
    let heading = if replies.is_empty() {
        "Side chats"
    } else {
        "Replies"
    };
    let side = shown_side_chat(ctx, &decision.id).map(|chat| chat.id.as_str());
    let shown = shown_reply(ctx, &decision.id).map(|reply| reply.id.as_str());
    let open = |reply_id: Option<String>| -> UiAction {
        CardsAction::OpenPlanReply {
            decision_id: decision.id.clone(),
            reply_id,
        }
        .into()
    };
    let chip = |test_id: &str, text: &str, active: bool, icon, action: UiAction| {
        chip_toggle(
            test_id,
            text,
            active,
            icon,
            action,
            ctx.is_hovered(test_id),
            tokens,
        )
        .with_selected(active)
    };
    let mut strip = Element::row(Role::TabList)
        .with_label(heading)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(22.0)
                .py(8.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .arrow_navigation(true)
        .child(label(
            heading,
            11.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(chip(
            "plan-reply-home",
            "Plan",
            shown.is_none() && side.is_none(),
            None,
            CardsAction::ShowSideChat {
                decision_id: decision.id.clone(),
                chat_id: None,
            }
            .into(),
        ));
    for reply in replies {
        let icon = if reply.working {
            Some(IconKind::Refresh)
        } else if reply.proposed_change.is_some() {
            Some(IconKind::Edit)
        } else {
            None
        };
        strip = strip.child(chip(
            &format!("plan-reply-tab-{}", reply.id),
            &reply.title,
            shown == Some(reply.id.as_str()),
            icon,
            open(Some(reply.id.clone())),
        ));
    }
    for chat in side_chats {
        strip = strip.child(chip(
            &format!("plan-side-tab-{}", chat.id),
            &chat.title,
            side == Some(chat.id.as_str()),
            Some(IconKind::MessageSquare),
            CardsAction::ShowSideChat {
                decision_id: decision.id.clone(),
                chat_id: Some(chat.id.clone()),
            }
            .into(),
        ));
    }
    if let Some(waiting) = waiting_text(applied_count(ctx, &decision.id)) {
        strip = strip.child(spacer()).child(label(
            waiting,
            11.0,
            FontWeight::Medium,
            tokens.accent_text,
        ));
    }
    Some(strip)
}

pub(super) fn markdown(ctx: &RenderCtx<'_>, key: String, task_id: &str, text: &str) -> Element {
    let view = ctx.state.features.documents.view(&key);
    let document = key.clone();
    let task_id = task_id.to_string();
    let events = move |event| {
        Some(
            DocumentsAction::Event {
                document: document.clone(),
                task_id: Some(task_id.clone()),
                event,
            }
            .into(),
        )
    };
    let mut rendered = MarkdownView::new(&key);
    rendered.events = Some(&events);
    rendered.state = Some(&view);
    rendered.view(text, ctx.tokens)
}

pub(super) fn user_bubble(ctx: &RenderCtx<'_>, text: &str) -> Element {
    let tokens = ctx.tokens;
    Element::column(Role::Region)
        .with_label("Your message")
        .with_style(LayoutStyle::column().w_full().px(10.0).py(8.0).shrink(0.0))
        .with_background(tokens.bg_surface_active)
        .with_radius(8.0)
        .child(paragraph(text, 13.0, tokens.text_primary, 1.45))
}

fn failure(ctx: &RenderCtx<'_>, reply: &OrchPlanReply, error: &str) -> Element {
    let tokens = ctx.tokens;
    let retry = PlanCommand::RetryReply {
        reply_id: reply.id.clone(),
    };
    Element::row(Role::Alert)
        .with_label(error)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(paragraph(error, 12.0, tokens.danger, 1.4))
        .child(button(
            "plan-reply-retry",
            "Try again",
            ButtonVariant::Secondary,
            None,
            UiAction::run(retry),
            ctx.is_hovered("plan-reply-retry"),
            ctx.is_focused("plan-reply-retry"),
            tokens,
        ))
}

pub(super) fn edit_blocks(ctx: &RenderCtx<'_>, edits: &[OrchPlanEdit]) -> Vec<Element> {
    let tokens = ctx.tokens;
    let block = |sign: &str, text: &str, color: roger_core::Color| {
        Element::row(Role::Region)
            .with_value(text.to_string())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(8.0)
                    .py(6.0)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_background(color.with_alpha(0.1))
            .with_radius(6.0)
            .child(mono_line(sign, 12.0, color))
            .child(paragraph(text, 12.5, tokens.text_primary, 1.45))
    };
    let mut blocks = Vec::new();
    for edit in edits {
        if let Some(heading) = edit.section_heading.as_deref() {
            blocks.push(label(heading, 11.5, FontWeight::Medium, tokens.text_muted));
        }
        if !edit.before.trim().is_empty() {
            blocks.push(block("-", &edit.before, tokens.danger));
        }
        if !edit.after.trim().is_empty() {
            blocks.push(block("+", &edit.after, tokens.success));
        }
    }
    blocks
}

fn change_preview(ctx: &RenderCtx<'_>, reply: &OrchPlanReply) -> Option<Element> {
    let tokens = ctx.tokens;
    let change = reply.proposed_change.as_ref()?;
    let mut preview = Element::column(Role::Region)
        .with_test_id("plan-reply-change")
        .with_label("Proposed change")
        .with_style(LayoutStyle::column().w_full().p(10.0).gap(8.0).shrink(0.0))
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(8.0)
        .child(label(
            "Proposed change",
            11.0,
            FontWeight::SemiBold,
            tokens.accent_text,
        ))
        .child(paragraph(
            change.summary.as_str(),
            13.0,
            tokens.text_primary,
            1.45,
        ));
    for block in edit_blocks(ctx, &change.edits) {
        preview = preview.child(block);
    }
    Some(preview)
}

fn conversation(ctx: &RenderCtx<'_>, reply: &OrchPlanReply) -> Element {
    let tokens = ctx.tokens;
    let cards = &ctx.state.features.cards;
    let progress = cards.plan_reply_progress.get(&reply.id);
    let mut body = scroll_area(ctx.ui, "plan-reply-body", tokens)
        .with_label(reply.title.as_str())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .px(22.0)
                .py(16.0)
                .gap(12.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(paragraph(
            reply.title.as_str(),
            15.0,
            tokens.text_strong,
            1.35,
        ));
    for quote in &reply.quotes {
        let heading = quote.section_heading.as_deref().unwrap_or("Plan");
        body = body.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().px(10.0).gap(2.0).shrink(0.0))
                .child(label(heading, 11.0, FontWeight::Medium, tokens.text_muted))
                .child(paragraph(
                    format!("“{}”", quote.text),
                    12.5,
                    tokens.text_secondary,
                    1.45,
                )),
        );
    }
    for message in &reply.messages {
        body = body.child(if message.role == "user" {
            user_bubble(ctx, &message.content)
        } else {
            markdown(
                ctx,
                format!("plan-reply-message:{}", message.id),
                &reply.task_id,
                &message.content,
            )
        });
    }
    if reply.working {
        let preview = progress.map_or("", |progress| progress.preview.as_str());
        if !preview.is_empty() {
            body = body.child(markdown(
                ctx,
                format!("plan-reply-live:{}", reply.id),
                &reply.task_id,
                preview,
            ));
        }
        let activity = progress
            .and_then(|progress| progress.activity.as_deref())
            .unwrap_or(if preview.is_empty() {
                "Thinking…"
            } else {
                "Writing…"
            });
        body = body.child(paragraph(activity, 12.0, tokens.text_muted, 1.4));
    }
    if let Some(queued) = ctx.state.queued_plan_reply(&reply.id) {
        body = body.child(user_bubble(ctx, queued)).child(label(
            "Queued",
            11.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    if let Some(error) = reply.error.as_deref().filter(|_| !reply.working) {
        body = body.child(failure(ctx, reply, error));
    }
    if let Some(preview) = change_preview(ctx, reply) {
        body = body.child(preview);
    }
    body
}

fn composer(ctx: &RenderCtx<'_>, reply: &OrchPlanReply) -> Element {
    let tokens = ctx.tokens;
    let field = plan_reply_field(&reply.id);
    let draft = ctx
        .state
        .features
        .cards
        .plan_reply_drafts
        .get(&reply.id)
        .map_or("", String::as_str);
    let send: UiAction = CardsAction::SendPlanReply(reply.id.clone()).into();
    let placeholder = if reply.proposed_change.is_some() {
        "Reply to adjust this change…"
    } else {
        "Reply…"
    };
    let editor = text_field(
        ctx.ui,
        &field,
        FieldProps {
            value: Some(draft),
            placeholder,
            size: 13.0,
            lines: 1..=6,
            submit_key: if ctx.state.send_with_cmd_enter {
                SubmitKey::CmdEnter
            } else {
                SubmitKey::Enter
            },
            on_submit: Some(send.clone()),
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label(format!("Reply about {}", reply.title));
    let text = if reply.working {
        "Queue reply"
    } else {
        "Reply"
    };
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(22.0)
                .py(10.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
                .child(editor),
        )
        .child(button(
            "plan-reply-send",
            text,
            ButtonVariant::Secondary,
            Some(IconKind::Send),
            send,
            ctx.is_hovered("plan-reply-send"),
            ctx.is_focused("plan-reply-send"),
            tokens,
        ))
}

fn footer(ctx: &RenderCtx<'_>, decision: &OrchDecision, reply: &OrchPlanReply) -> Element {
    let tokens = ctx.tokens;
    let replies = ctx
        .state
        .plan_replies_for(&decision.id)
        .filter(|other| other.kind == "reply");
    let status = status_line(
        open_replies(ctx, &decision.id).len(),
        replies.count(),
        applied_count(ctx, &decision.id),
        reply.proposed_change.is_some(),
    );
    let finish = |test_id: &str, text: &str, variant, command: PlanCommand, blocked: bool| {
        let element = button(
            test_id,
            text,
            variant,
            None,
            UiAction::run(command.clone()),
            ctx.is_hovered(test_id),
            ctx.is_focused(test_id),
            tokens,
        );
        if blocked || ctx.state.is_loading(command) {
            element.with_disabled(true).with_effects(0.5, 0.0, 0.0)
        } else {
            element
        }
    };
    let has_change = reply.proposed_change.is_some();
    let mut row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(22.0)
                .py(11.0)
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            label(status.clone(), 11.0, FontWeight::Regular, tokens.text_muted)
                .with_test_id("plan-reply-status")
                .with_label(status),
        )
        .child(spacer())
        .child(finish(
            "plan-reply-dismiss",
            "Dismiss",
            if has_change {
                ButtonVariant::Ghost
            } else {
                ButtonVariant::Secondary
            },
            PlanCommand::DismissReply {
                reply_id: reply.id.clone(),
            },
            false,
        ));
    if has_change {
        row = row.child(finish(
            "plan-reply-apply",
            "Apply to plan",
            ButtonVariant::Primary,
            PlanCommand::ApplyReply {
                reply_id: reply.id.clone(),
            },
            reply.working || ctx.state.queued_plan_reply(&reply.id).is_some(),
        ));
    }
    row
}

pub fn has_open_reply<'a>(ctx: &'a RenderCtx<'a>, decision: &'a OrchDecision) -> bool {
    shown_side_chat(ctx, &decision.id).is_some() || shown_reply(ctx, &decision.id).is_some()
}

pub fn plan_reply_pane<'a>(
    ctx: &'a RenderCtx<'a>,
    base: Element,
    decision: &'a OrchDecision,
) -> Element {
    if let Some(chat) = shown_side_chat(ctx, &decision.id) {
        return side_chat_pane(ctx, base, chat);
    }
    let Some(reply) = shown_reply(ctx, &decision.id) else {
        return base;
    };
    base.child(divider(ctx.tokens))
        .child(conversation(ctx, reply))
        .child(divider(ctx.tokens))
        .child(composer(ctx, reply))
        .child(divider(ctx.tokens))
        .child(footer(ctx, decision, reply))
}
