use super::plan_replies::{edit_blocks, markdown, user_bubble};
use crate::main_view::RenderCtx;
use roger_core::{Border, CardsAction, FontWeight, IconKind, Role, SubmitKey, UiAction};
use roger_kit::{
    button, divider, label, paragraph, scroll_area, spacer, text_field, ButtonVariant, FieldProps,
};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchDecision, OrchPlanSideChat, PlanCommand, StreamTarget};
use roger_state::fields::chat_field;
use roger_state::logic::plan::plan_side_chats::{active_edit_count, side_chats_for_decision};

pub(super) fn shown_side_chat<'a>(
    ctx: &'a RenderCtx<'a>,
    decision_id: &str,
) -> Option<&'a OrchPlanSideChat> {
    let chats = &ctx.state.features.chats;
    let shown = chats.active_plan_side_chat.get(decision_id)?;
    side_chats_for_decision(&chats.plan_side_chats, decision_id)
        .into_iter()
        .find(|chat| chat.id == *shown)
}

fn action_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    action: UiAction,
    blocked: bool,
) -> Element {
    let element = button(
        test_id,
        text,
        variant,
        icon,
        action,
        ctx.is_hovered(test_id),
        ctx.is_focused(test_id),
        ctx.tokens,
    );
    if blocked {
        element.with_disabled(true).with_effects(0.5, 0.0, 0.0)
    } else {
        element
    }
}

fn row(padding_y: f32) -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .px(22.0)
            .py(padding_y)
            .gap(8.0)
            .align(Align::Center)
            .shrink(0.0),
    )
}

fn edits(ctx: &RenderCtx<'_>, mut body: Element, chat: &OrchPlanSideChat) -> Element {
    let tokens = ctx.tokens;
    for edit in &chat.edits {
        let test_id = format!("plan-side-undo-{}", edit.id);
        let text = if edit.undone { "Redo" } else { "Undo" };
        let toggle = PlanCommand::UndoSideChatEdit {
            decision_id: chat.decision_id.clone(),
            chat_id: chat.id.clone(),
            edit_id: edit.id.clone(),
            undone: !edit.undone,
        };
        let head = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(paragraph(
                edit.summary.as_str(),
                12.5,
                if edit.undone {
                    tokens.text_muted
                } else {
                    tokens.text_primary
                },
                1.4,
            ))
            .child(spacer())
            .child(action_button(
                ctx,
                &test_id,
                text,
                ButtonVariant::Ghost,
                None,
                UiAction::run(toggle),
                chat.status != "open",
            ));
        let mut card = Element::column(Role::Region)
            .with_label(format!("Edit: {}", edit.summary))
            .with_style(LayoutStyle::column().w_full().p(10.0).gap(8.0).shrink(0.0))
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(8.0)
            .child(head);
        if !edit.undone {
            for block in edit_blocks(ctx, &edit.spec_edits) {
                card = card.child(block);
            }
        }
        body = body.child(card);
    }
    body
}

fn conversation(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let tokens = ctx.tokens;
    let target = StreamTarget::PlanSideChat {
        chat_id: chat.id.clone(),
    };
    let mut body = scroll_area(ctx.ui, "plan-side-body", tokens)
        .with_label(chat.title.as_str())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .px(22.0)
                .py(16.0)
                .gap(12.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        );
    if !chat.highlight_text.is_empty() {
        let heading = chat.section_heading.as_deref().unwrap_or("Plan");
        body = body
            .child(label(heading, 11.0, FontWeight::Medium, tokens.text_muted))
            .child(paragraph(
                format!("“{}”", chat.highlight_text),
                12.5,
                tokens.text_secondary,
                1.45,
            ));
    }
    for message in &chat.messages {
        body = body.child(if message.role == "user" {
            user_bubble(ctx, &message.content)
        } else {
            markdown(
                ctx,
                format!("plan-side-message:{}", message.id),
                &chat.task_id,
                &message.content,
            )
        });
    }
    if let Some(live) = ctx.state.features.chats.live_reply(&target) {
        if let Some(prompt) = live.prompt.as_deref() {
            body = body.child(user_bubble(ctx, prompt));
        }
        body = body.child(if live.text.is_empty() {
            paragraph("Thinking…", 12.0, tokens.text_muted, 1.4)
        } else {
            markdown(
                ctx,
                format!("plan-side-live:{}", chat.id),
                &chat.task_id,
                &live.text,
            )
        });
    }
    body = edits(ctx, body, chat);
    if let Some(note) = chat.conflict_note.as_deref() {
        body = body.child(paragraph(note, 12.0, tokens.warning, 1.4));
    }
    body
}

fn composer(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let target = StreamTarget::PlanSideChat {
        chat_id: chat.id.clone(),
    };
    let field = chat_field(&target);
    let draft = ctx
        .state
        .features
        .chats
        .drafts
        .get(&target.key())
        .map_or("", String::as_str);
    let replying = ctx.state.features.chats.live_reply(&target).is_some();
    let send: UiAction = CardsAction::SendSideChat {
        decision_id: chat.decision_id.clone(),
        chat_id: chat.id.clone(),
    }
    .into();
    let editor = text_field(
        ctx.ui,
        &field,
        FieldProps {
            value: Some(draft),
            placeholder: "Ask about this part of the plan…",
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
        ctx.tokens,
    )
    .with_label(format!("Message {}", chat.title));
    let button = if replying {
        action_button(
            ctx,
            "plan-side-stop",
            "Stop",
            ButtonVariant::Secondary,
            None,
            CardsAction::StopSideChat(chat.id.clone()).into(),
            false,
        )
    } else {
        action_button(
            ctx,
            "plan-side-send",
            "Send",
            ButtonVariant::Secondary,
            Some(IconKind::Send),
            send,
            draft.trim().is_empty(),
        )
    };
    row(10.0)
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
                .child(editor),
        )
        .child(button)
}

fn footer(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let tokens = ctx.tokens;
    let replying = ctx
        .state
        .features
        .chats
        .live_reply(&StreamTarget::PlanSideChat {
            chat_id: chat.id.clone(),
        })
        .is_some();
    let discard = PlanCommand::DiscardSideChat {
        decision_id: chat.decision_id.clone(),
        chat_id: chat.id.clone(),
    };
    let merged = chat.status == "merged";
    let mut footer = row(11.0);
    if merged {
        footer = footer.child(label(
            "Merged into plan",
            11.0,
            FontWeight::Medium,
            tokens.success,
        ));
    }
    let busy = ctx.state.is_loading(discard.clone());
    footer = footer.child(spacer()).child(action_button(
        ctx,
        "plan-side-discard",
        if merged { "Close tab" } else { "Discard" },
        ButtonVariant::Ghost,
        None,
        UiAction::run(discard),
        busy,
    ));
    if merged {
        return footer;
    }
    let merge = PlanCommand::MergeSideChat {
        decision_id: chat.decision_id.clone(),
        chat_id: chat.id.clone(),
    };
    let blocked = replying || active_edit_count(chat) == 0 || ctx.state.is_loading(merge.clone());
    footer.child(action_button(
        ctx,
        "plan-side-merge",
        "Merge into plan",
        ButtonVariant::Primary,
        None,
        UiAction::run(merge),
        blocked,
    ))
}

pub(super) fn side_chat_pane(
    ctx: &RenderCtx<'_>,
    base: Element,
    chat: &OrchPlanSideChat,
) -> Element {
    base.child(divider(ctx.tokens))
        .child(conversation(ctx, chat))
        .child(divider(ctx.tokens))
        .child(composer(ctx, chat))
        .child(divider(ctx.tokens))
        .child(footer(ctx, chat))
}

pub fn unmerged_bar(ctx: &RenderCtx<'_>, decision: &OrchDecision) -> Option<Element> {
    let asked = ctx.state.features.cards.confirm_unmerged.as_deref() == Some(&decision.id);
    let count = ctx.state.unmerged_side_chat_count(&decision.id);
    if !asked || count == 0 {
        return None;
    }
    let has = if count == 1 { "chat has" } else { "chats have" };
    let text = format!("{count} side {has} unmerged edits");
    let approve = UiAction::ApproveDecision {
        decision_id: decision.id.clone(),
    };
    Some(
        row(8.0)
            .with_role(Role::Alert)
            .with_label("Unmerged side-chat edits")
            .with_background(ctx.tokens.warning.with_alpha(0.12))
            .child(paragraph(text, 12.0, ctx.tokens.text_primary, 1.4))
            .child(spacer())
            .child(action_button(
                ctx,
                "plan-unmerged-cancel",
                "Cancel",
                ButtonVariant::Ghost,
                None,
                CardsAction::CancelUnmergedApprove.into(),
                false,
            ))
            .child(action_button(
                ctx,
                "plan-unmerged-approve",
                "Approve without them",
                ButtonVariant::Secondary,
                None,
                approve,
                false,
            ))
            .child(action_button(
                ctx,
                "plan-unmerged-merge",
                "Merge all",
                ButtonVariant::Primary,
                None,
                CardsAction::MergeSideChats(decision.id.clone()).into(),
                false,
            )),
    )
}
