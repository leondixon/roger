use super::note::docked;
use super::plan_replies::{edit_blocks, markdown};
use crate::features::artifacts::chat::model_picker;
use crate::features::chats::{transcript, Entry, Kind, Transcript};
use crate::features::composer::{Composer, Stop};
use crate::main_view::RenderCtx;
use roger_core::{Border, CardsAction, FontWeight, IconKind, Role, SidePlanView, UiAction};
use roger_kit::{
    button, chip_toggle, divider, label, paragraph, scroll_area, spacer, ButtonVariant,
};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_protocol::{
    OrchDecision, OrchPlanSideChat, PatchSideChatModelBody, PlanCommand, StreamTarget,
};
use roger_state::fields::chat_field;
use roger_state::logic::plan::plan_side_chats::{
    active_edit_count, resolve_effective_plan, side_chats_for_decision,
};

pub(crate) fn shown_side_chat<'a>(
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

const STACK_BELOW: f32 = 780.0;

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

fn after_messages(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let column = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(12.0).shrink(0.0));
    let body = edits(ctx, column, chat);
    match chat.conflict_note.as_deref() {
        Some(note) => body.child(paragraph(note, 12.0, ctx.tokens.warning, 1.4)),
        None => body,
    }
}

fn conversation(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let tokens = ctx.tokens;
    let target = StreamTarget::PlanSideChat {
        chat_id: chat.id.clone(),
    };
    let entries: Vec<Entry<'_>> = chat
        .messages
        .iter()
        .map(|message| Entry {
            id: &message.id,
            user: message.role == "user",
            content: &message.content,
            attachments: &message.attachments,
            tool_calls: &message.tool_calls,
        })
        .collect();
    let count = entries.len();
    let below = |at: usize| (at + 1 == count).then(|| after_messages(ctx, chat));
    let empty = if count == 0 {
        after_messages(ctx, chat)
    } else {
        spacer()
    };
    let chats = &ctx.state.features.chats;
    let mut body = Element::column(Role::Region)
        .with_label(chat.title.as_str())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        );
    if !chat.highlight_text.is_empty() {
        let heading = chat.section_heading.as_deref().unwrap_or("Plan");
        body = body.child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .px(18.0)
                        .py(10.0)
                        .gap(4.0)
                        .shrink(0.0),
                )
                .child(label(heading, 11.0, FontWeight::Medium, tokens.text_muted))
                .child(paragraph(
                    format!("“{}”", chat.highlight_text),
                    12.5,
                    tokens.text_secondary,
                    1.45,
                )),
        );
    }
    body.child(transcript(
        ctx,
        Transcript {
            id: format!("plan-side:{}", chat.id),
            kind: Kind::Chat,
            entries,
            live: ctx.state.shown_reply(&target),
            error: chats.reply_error(&target),
            empty,
            below: Some(&below),
        },
    ))
}

fn composer(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let target = StreamTarget::PlanSideChat {
        chat_id: chat.id.clone(),
    };
    let key = target.key();
    let field = chat_field(&target);
    let drafts = &ctx.state.features.chats.drafts;
    let replying = ctx.state.features.chats.live_reply(&target).is_some();
    let props = Composer {
        field: &field,
        draft: &key,
        value: drafts.get(&key).map_or("", String::as_str),
        placeholder: "Ask about this part of the plan…",
        lines: 1..=6,
        submit: CardsAction::SendSideChat {
            decision_id: chat.decision_id.clone(),
            chat_id: chat.id.clone(),
        }
        .into(),
        send_label: "Send",
        stop: replying.then(|| Stop {
            label: "Stop",
            action: CardsAction::StopSideChat(chat.id.clone()).into(),
        }),
        catch_all: false,
    };
    docked(ctx, "plan-side-composer".to_string(), &props)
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

fn has_draft(chat: &OrchPlanSideChat) -> bool {
    chat.status == "open"
        && (active_edit_count(chat) > 0
            || chat.draft_spec_markdown.is_some()
            || chat.draft_questions.is_some())
}

fn toolbar(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat, shown: SidePlanView) -> Element {
    let show = |test_id: &str, text: &str, active: bool, view: SidePlanView| {
        let action = CardsAction::ShowSidePlan {
            chat_id: chat.id.clone(),
            view,
        };
        chip_toggle(
            test_id,
            text,
            active,
            None,
            action.into(),
            ctx.is_hovered(test_id),
            ctx.tokens,
        )
        .with_selected(active)
    };
    let mut bar = row(8.0);
    if has_draft(chat) {
        let chatting = shown == SidePlanView::Chat;
        bar = bar
            .child(show(
                "plan-side-view-chat",
                "Chat",
                chatting,
                SidePlanView::Chat,
            ))
            .child(show(
                "plan-side-view-draft",
                "Draft plan",
                !chatting,
                SidePlanView::Draft,
            ));
        if !chatting {
            let base = shown == SidePlanView::Base;
            let (text, next) = if base {
                ("Back to branch", SidePlanView::Draft)
            } else {
                ("View base", SidePlanView::Base)
            };
            bar = bar.child(show("plan-side-view-base", text, false, next));
        }
    }
    let task = ctx.state.task_by_id(&chat.task_id);
    let replying = ctx
        .state
        .features
        .chats
        .live_reply(&StreamTarget::PlanSideChat {
            chat_id: chat.id.clone(),
        })
        .is_some();
    let picker = model_picker(
        ctx,
        "plan-side-model",
        task.map_or("", |task| task.model.as_str()),
        chat.model_override.as_deref().unwrap_or_default(),
        chat.status != "open" || replying,
        |model_override| {
            UiAction::run(PlanCommand::SetSideChatModel {
                decision_id: chat.decision_id.clone(),
                chat_id: chat.id.clone(),
                body: PatchSideChatModelBody { model_override },
            })
        },
    );
    bar.child(spacer()).child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().shrink(0.0))
            .child(picker),
    )
}

fn draft_plan(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat, shown: SidePlanView) -> Element {
    let tokens = ctx.tokens;
    let decision = ctx.state.decision_by_id(&chat.decision_id);
    let questions = decision.map_or(&[][..], |decision| &decision.questions);
    let base = ctx.state.features.cards.plan_view.as_ref();
    let plan = resolve_effective_plan(
        base.map_or("", |view| view.text()),
        questions,
        Some(chat),
        true,
        shown == SidePlanView::Base,
    );
    let note = if plan.is_branch_preview {
        "Branch preview, not merged yet"
    } else {
        "Base plan, without this chat's edits"
    };
    let mut body = scroll_area(ctx.ui, "plan-side-draft", tokens)
        .with_label(note)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .px(22.0)
                .py(10.0)
                .gap(12.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        )
        .child(label(note, 11.0, FontWeight::SemiBold, tokens.text_muted))
        .child(markdown(
            ctx,
            format!("plan-side-draft:{}:{}", chat.id, plan.is_branch_preview),
            &chat.task_id,
            plan.markdown,
        ));
    if plan.questions != questions {
        body = body.child(label(
            "Decisions in this draft",
            11.0,
            FontWeight::SemiBold,
            tokens.text_muted,
        ));
        for question in plan.questions {
            body = body.child(paragraph(
                question.prompt.as_str(),
                12.5,
                tokens.text_primary,
                1.45,
            ));
        }
    }
    body
}

fn side_chat_column(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let shown = ctx.state.features.cards.side_plan.get(&chat.id);
    let shown = shown
        .copied()
        .filter(|_| has_draft(chat))
        .unwrap_or_default();
    let body = match shown {
        SidePlanView::Chat => conversation(ctx, chat),
        SidePlanView::Draft | SidePlanView::Base => draft_plan(ctx, chat, shown),
    };
    Element::column(Role::Region)
        .with_test_id("plan-split-side")
        .with_label("Plan side chat")
        .with_style(LayoutStyle::column().min_w(0.0).min_h(0.0).clip())
        .child(toolbar(ctx, chat, shown))
        .child(body)
        .child(divider(ctx.tokens))
        .child(composer(ctx, chat))
        .child(divider(ctx.tokens))
        .child(footer(ctx, chat))
}

pub fn beside_side_chat(
    ctx: &RenderCtx<'_>,
    mut card: Element,
    above_plan: usize,
    chat: &OrchPlanSideChat,
    width: f32,
) -> Element {
    let stacked = width <= STACK_BELOW;
    let plan = card.children.split_off(above_plan);
    let mut main = Element::column(Role::Region)
        .with_test_id("plan-split-main")
        .with_label("Plan")
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .clip(),
        )
        .children(plan);
    let mut side = side_chat_column(ctx, chat);
    let (mut split, rule) = if stacked {
        main.style.height = Dim::Px(0.0);
        side.style.height = Dim::Px(0.0);
        side.style.flex_grow = 1.0;
        let split = Element::column(Role::Region).with_style(LayoutStyle::column());
        (split, divider(ctx.tokens))
    } else {
        side.style.width = Dim::Px((width * 0.38).clamp(350.0, 450.0));
        side.style.flex_shrink = 0.0;
        let rule = Element::container(Role::Separator)
            .with_style(LayoutStyle::default().w(1.0).shrink(0.0))
            .with_background(ctx.tokens.border_subtle);
        let split = Element::row(Role::Region).with_style(LayoutStyle::row());
        (split, rule)
    };
    split.style.width = Dim::Percent(100.0);
    split.style.height = Dim::Px(ctx.viewport.height);
    split.style.min_height = Dim::Px(0.0);
    split.style.flex_shrink = 1.0;
    card.child(divider(ctx.tokens))
        .child(split.child(main).child(rule).child(side))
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
