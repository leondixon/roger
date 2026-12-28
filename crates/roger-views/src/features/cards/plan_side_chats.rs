use super::note::box_composer;
use super::plan_replies::{edit_blocks, markdown};
use crate::features::chats::{
    brand_logo, side_chat_effort_controls, side_chat_model_popover, thread_proposal_list,
    transcript, Entry, Kind, Transcript,
};
use crate::features::composer::{Composer, Stop};
use crate::features::widgets::icon_button;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, CardsAction, Color, CursorKind, Edges, FontWeight, IconKind, Role,
    ScrollAxis, Shadow, SidePlanView, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{
    button, chip_toggle, divider, label, paragraph, scroll_area, scroll_axis, scroll_into_view,
    scroll_scope, spacer, ButtonVariant,
};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_protocol::{
    OrchDecision, OrchPlanSideChat, PatchSideChatModelBody, PlanCommand, StreamTarget,
};
use roger_state::fields::chat_field;
use roger_state::logic::integrations::models::{
    build_side_chat_model_options, build_unified_model_families, format_task_model_label,
    resolve_side_chat_effort_picker, resolve_side_chat_model_display, strip_effort_label_suffix,
};
use roger_state::logic::plan::plan_side_chats::{
    active_edit_count, resolve_effective_plan, side_chats_for_decision,
};
use roger_state::DeckCard;

pub(crate) fn plan_side_chat_button(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    let decision_id = card.decision_id.as_deref()?;
    let chats = side_chats_for_decision(&ctx.state.features.chats.plan_side_chats, decision_id);
    let first = chats.first()?;
    let open = shown_side_chat(ctx, decision_id).is_some();
    let test_id = if open {
        "plan-side-toggle".to_string()
    } else {
        format!("plan-side-tab-{}", first.id)
    };
    let hovered = ctx.is_hovered(&test_id);
    let tokens = ctx.tokens;
    let text = if chats.len() == 1 {
        "Side chat".to_string()
    } else {
        format!("Side chats ({})", chats.len())
    };
    let fg = if open {
        tokens.accent_text
    } else if hovered {
        tokens.text_strong
    } else {
        tokens.text_muted
    };
    let bg = if open {
        tokens.accent_soft
    } else if hovered {
        tokens.bg_surface_hover
    } else {
        Color::TRANSPARENT
    };
    let action = CardsAction::ShowSideChat {
        decision_id: decision_id.to_string(),
        chat_id: if open { None } else { Some(first.id.clone()) },
    }
    .into();
    Some(
        Element::row(Role::Button)
            .with_test_id(test_id)
            .with_label(text.clone())
            .with_selected(open)
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .align(Align::Center)
                    .gap(4.0)
                    .px(6.0)
                    .py(3.0)
                    .shrink(0.0),
            )
            .with_radius(6.0)
            .with_background(bg)
            .child(Element::icon(IconKind::MessageSquare, fg, 11.0))
            .child(label(text, 11.0, FontWeight::Medium, fg)),
    )
}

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

pub(crate) fn plan_side_branch_pill(ctx: &RenderCtx<'_>, decision_id: &str) -> Option<Element> {
    let chat = shown_side_chat(ctx, decision_id)?;
    if chat.applied_live {
        return None;
    }
    let count = active_edit_count(chat);
    if count == 0 {
        return None;
    }
    let tokens = ctx.tokens;
    let shown = ctx
        .state
        .features
        .cards
        .side_plan
        .get(&chat.id)
        .copied()
        .unwrap_or_default();
    let viewing_base = shown == SidePlanView::Base;
    let next = if viewing_base {
        SidePlanView::Draft
    } else {
        SidePlanView::Base
    };
    let toggle_id = "plan-stepper-branch-toggle";
    let hovered = ctx.is_hovered(toggle_id);
    let noun = if count == 1 { "edit" } else { "edits" };
    let dark = tokens.theme == ThemeMode::Dark;
    let border_alpha = if dark { 0.36 } else { 0.30 };
    Some(
        Element::row(Role::Status)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::new(3.0, 4.0, 3.0, 9.0))
                    .gap(7.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.warning.with_alpha(0.14))
            .with_border(Border::new(1.0, tokens.warning.with_alpha(border_alpha)))
            .with_radius(999.0)
            .child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                    .with_background(tokens.spark)
                    .with_radius(3.0),
            )
            .child(label(
                format!("Branch · {count} live {noun}"),
                11.0,
                FontWeight::Medium,
                tokens.text_primary,
            ))
            .child(
                Element::row(Role::Button)
                    .with_test_id(toggle_id)
                    .with_label(if viewing_base {
                        "Back to branch"
                    } else {
                        "View base"
                    })
                    .with_action(
                        CardsAction::ShowSidePlan {
                            chat_id: chat.id.clone(),
                            view: next,
                        }
                        .into(),
                    )
                    .with_focusable(true)
                    .with_cursor(CursorKind::Pointer)
                    .with_style(
                        LayoutStyle::row()
                            .padding(Edges::xy(7.0, 1.0))
                            .align(Align::Center)
                            .shrink(0.0),
                    )
                    .with_background(if hovered {
                        tokens.bg_surface_hover
                    } else {
                        tokens.bg_surface
                    })
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(999.0)
                    .child(label(
                        if viewing_base {
                            "Back to branch"
                        } else {
                            "View base"
                        },
                        11.0,
                        FontWeight::Medium,
                        if hovered {
                            tokens.text_strong
                        } else {
                            tokens.text_primary
                        },
                    )),
            ),
    )
}

pub(crate) fn settled_edits_pill(ctx: &RenderCtx<'_>, decision_id: &str) -> Option<Element> {
    let settled = ctx.state.settled_plan_pills(decision_id);
    if settled.is_empty() {
        return None;
    }
    let tokens = ctx.tokens;
    let test_id = "plan-settled-edits";
    let hovered = ctx.is_hovered(test_id);
    let text = format!("Edits ({})", settled.len());
    Some(
        Element::row(Role::Button)
            .with_test_id(test_id)
            .with_label(text.clone())
            .with_tooltip("Show settled plan refinements")
            .with_action(CardsAction::RestoreSettledRefinements(decision_id.to_string()).into())
            .with_focusable(true)
            .with_focused(ctx.is_focused(test_id))
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(8.0, 3.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            })
            .with_border(Border::new(
                1.0,
                if hovered {
                    tokens.border_medium
                } else {
                    tokens.border_subtle
                },
            ))
            .with_radius(999.0)
            .child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                    .with_background(tokens.success)
                    .with_radius(2.5),
            )
            .child(label(
                text,
                11.0,
                FontWeight::Medium,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
            )),
    )
}

pub(crate) fn floating_refinement_pills(
    ctx: &RenderCtx<'_>,
    decision_id: &str,
) -> Option<Element> {
    let pills = ctx.state.floating_plan_pills(decision_id);
    if pills.is_empty() {
        return None;
    }
    let tokens = ctx.tokens;
    let active_id = shown_side_chat(ctx, decision_id).map(|chat| chat.id.as_str());
    let dark = tokens.theme == ThemeMode::Dark;
    let shadow = Shadow {
        offset_x: 0.0,
        offset_y: 2.0,
        blur: 8.0,
        spread: 0.0,
        color: Color::rgba(0.0, 0.0, 0.0, if dark { 0.34 } else { 0.12 }),
    };

    let area = scroll_scope(
        scroll_area(ctx.ui, "plan-refinement-pills-scroll", tokens),
        ctx.ui,
        decision_id,
    );
    let mut row = scroll_axis(area, ScrollAxis::Horizontal)
        .with_test_id("plan-refinement-pills")
        .with_role(Role::Region)
        .with_label("Active plan refinements")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        );
    if let Some(scroll) = row.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }

    for chat in pills {
        let selected = active_id == Some(chat.id.as_str());
        let pill_id = format!("plan-pill-{}", chat.id);
        let settle_id = format!("plan-pill-settle-{}", chat.id);
        let hovered = ctx.is_hovered(&pill_id);
        let close_hovered = ctx.is_hovered(&settle_id);
        let edits = active_edit_count(chat);

        let lead = if chat.working {
            Element::icon(IconKind::Loader2, tokens.accent_text, 12.0)
        } else if chat.error.is_some() {
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.danger)
                .with_radius(3.0)
        } else if chat.conflict_note.is_some() {
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.warning)
                .with_radius(3.0)
        } else if edits > 0 {
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(tokens.success)
                .with_radius(3.0)
        } else {
            Element::icon(IconKind::MessageSquare, tokens.text_muted, 11.0)
        };

        let title = label(
            chat.title.as_str(),
            11.5,
            if selected {
                FontWeight::SemiBold
            } else {
                FontWeight::Medium
            },
            if selected {
                tokens.accent_text
            } else {
                tokens.text_primary
            },
        )
        .ellipsis()
        .with_style(LayoutStyle::default().max_w(180.0).min_w(0.0).shrink(1.0));

        let mut main_btn = Element::row(Role::Button)
            .with_test_id(&pill_id)
            .with_label(chat.title.clone())
            .with_selected(selected)
            .with_action(
                CardsAction::ShowSideChat {
                    decision_id: decision_id.to_string(),
                    chat_id: if selected {
                        None
                    } else {
                        Some(chat.id.clone())
                    },
                }
                .into(),
            )
            .with_focusable(true)
            .with_focused(ctx.is_focused(&pill_id))
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .h(28.0)
                    .padding(Edges::new(0.0, 4.0, 0.0, 10.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(lead)
            .child(title);

        if chat.working {
            if let Some(activity) = ctx
                .state
                .plan_side_chat_progress(&chat.id)
                .and_then(|p| p.activity.as_deref())
                .filter(|s| !s.trim().is_empty())
            {
                main_btn = main_btn.child(
                    label(activity, 10.5, FontWeight::Regular, tokens.text_muted)
                        .ellipsis()
                        .with_style(LayoutStyle::default().max_w(120.0).min_w(0.0).shrink(1.0)),
                );
            }
        } else if edits > 0 {
            let badge_text = if chat.applied_live {
                format!("{edits} applied")
            } else {
                format!("{edits} staged")
            };
            main_btn = main_btn.child(label(
                badge_text,
                10.5,
                FontWeight::Medium,
                if chat.applied_live {
                    tokens.success
                } else {
                    tokens.warning
                },
            ));
        }

        let close_action = if chat.applied_live || edits > 0 || chat.working {
            UiAction::run(PlanCommand::SettleSideChat {
                decision_id: decision_id.to_string(),
                chat_id: chat.id.clone(),
                settled: true,
            })
        } else {
            UiAction::run(PlanCommand::DiscardSideChat {
                decision_id: decision_id.to_string(),
                chat_id: chat.id.clone(),
            })
        };

        let close_btn = Element::row(Role::Button)
            .with_test_id(&settle_id)
            .with_label(format!("Settle {}", chat.title))
            .with_tooltip(if chat.applied_live || edits > 0 {
                "Keep edits and hide pill"
            } else {
                "Dismiss pill"
            })
            .with_action(close_action)
            .with_focusable(true)
            .with_focused(ctx.is_focused(&settle_id))
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w(20.0)
                    .h(20.0)
                    .align(Align::Center)
                    .justify(roger_layout::Justify::Center)
                    .shrink(0.0),
            )
            .with_radius(999.0)
            .with_background(if close_hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .child(Element::icon(
                IconKind::X,
                if close_hovered {
                    tokens.text_strong
                } else {
                    tokens.text_muted
                },
                10.0,
            ));

        let bg = if selected {
            tokens.accent_soft
        } else if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_elevated
        };
        let border = if selected {
            tokens.accent_border
        } else if hovered {
            tokens.border_medium
        } else {
            tokens.border_subtle
        };

        let pill = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .h(28.0)
                    .padding(Edges::new(0.0, 4.0, 0.0, 0.0))
                    .gap(2.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(bg)
            .with_border(Border::new(1.0, border))
            .with_radius(999.0)
            .with_shadow(shadow)
            .child(main_btn)
            .child(close_btn);

        row = row.child(pill);
    }

    Some(row)
}

fn sm_action_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    action: UiAction,
    blocked: bool,
) -> Element {
    let mut element = button(
        test_id,
        text,
        variant,
        icon,
        action,
        ctx.is_hovered(test_id),
        ctx.is_focused(test_id),
        ctx.tokens,
    );
    element.style.height = Dim::Px(26.0);
    element.style.padding = Edges::xy(10.0, 0.0);
    element = element.with_radius(7.0);
    for child in &mut element.children {
        if let roger_layout::ElementKind::Text { style, .. } = &mut child.kind {
            style.size = 12.0;
        }
    }
    if blocked {
        element.with_disabled(true).with_effects(0.5, 0.0, 0.0)
    } else {
        element
    }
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
        let icon = if edit.undone {
            IconKind::Redo2
        } else {
            IconKind::Undo2
        };
        let dot_color = if edit.undone {
            tokens.text_muted.with_alpha(0.45)
        } else if chat.applied_live {
            tokens.success
        } else {
            tokens.spark
        };
        let section_heading = edit
            .spec_edits
            .first()
            .and_then(|e| e.section_heading.as_deref())
            .or(chat.section_heading.as_deref());
        let mut head = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                    .with_background(dot_color)
                    .with_radius(2.5),
            )
            .child(
                paragraph(
                    edit.summary.as_str(),
                    11.5,
                    if edit.undone {
                        tokens.text_muted
                    } else {
                        tokens.text_primary
                    },
                    1.35,
                )
                .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
            )
            .child(action_button(
                ctx,
                &test_id,
                text,
                ButtonVariant::Ghost,
                Some(icon),
                UiAction::run(toggle),
                chat.status != "open",
            ));
        if chat.applied_live {
            if let Some(heading) = section_heading.filter(|h| !h.trim().is_empty()) {
                let jump_id = format!("plan-side-edit-jump-{}", edit.id);
                let jump_hovered = ctx.is_hovered(&jump_id);
                let fg = if jump_hovered {
                    tokens.text_strong
                } else {
                    tokens.text_muted
                };
                head = head.child(
                    Element::row(Role::Button)
                        .with_test_id(&jump_id)
                        .with_label(format!("Jump to {heading}"))
                        .with_tooltip(format!("View {heading} in plan"))
                        .with_action(
                            CardsAction::ViewInPlan {
                                decision_id: chat.decision_id.clone(),
                                heading: Some(heading.to_string()),
                            }
                            .into(),
                        )
                        .with_focusable(true)
                        .with_focused(ctx.is_focused(&jump_id))
                        .with_cursor(CursorKind::Pointer)
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(4.0, 2.0))
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_radius(4.0)
                        .child(Element::icon(IconKind::ArrowUpRight, fg, 12.0)),
                );
            }
        }
        let mut card = Element::column(Role::Region)
            .with_label(format!("Edit: {}", edit.summary))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(10.0, 7.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(8.0)
            .child(head);
        if !chat.applied_live && !edit.undone {
            for block in edit_blocks(ctx, &edit.spec_edits) {
                card = card.child(block);
            }
        }
        body = body.child(card);
    }
    body
}

fn after_messages(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let tokens = ctx.tokens;
    let mut column = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(12.0).shrink(0.0));
    if chat.working {
        let progress = ctx.state.plan_side_chat_progress(&chat.id);
        let preview = progress.map_or("", |p| p.preview.as_str());
        if !preview.is_empty() {
            column = column.child(markdown(
                ctx,
                format!("plan-side-live:{}", chat.id),
                &chat.task_id,
                preview,
            ));
        }
        let activity = progress
            .and_then(|p| p.activity.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(if preview.is_empty() {
                "Thinking…"
            } else {
                "Writing…"
            });
        column = column.child(
            Element::row(Role::Status)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(6.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::Loader2, tokens.accent_text, 12.0))
                .child(paragraph(activity, 12.0, tokens.text_muted, 1.4)),
        );
    }
    if let Some(error) = chat.error.as_deref().filter(|_| !chat.working) {
        let retry = PlanCommand::RetrySideChat {
            decision_id: chat.decision_id.clone(),
            chat_id: chat.id.clone(),
        };
        column = column.child(
            Element::row(Role::Alert)
                .with_label(error)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(
                    paragraph(error, 12.0, tokens.danger, 1.4)
                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                )
                .child(button(
                    "plan-side-retry",
                    "Try again",
                    ButtonVariant::Secondary,
                    None,
                    UiAction::run(retry),
                    ctx.is_hovered("plan-side-retry"),
                    ctx.is_focused("plan-side-retry"),
                    tokens,
                )),
        );
    }
    let body = edits(ctx, column, chat);
    match chat.conflict_note.as_deref() {
        Some(note) => body.child(paragraph(note, 12.0, tokens.warning, 1.4)),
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
    let below = |at: usize| {
        let proposals = chat
            .messages
            .get(at)
            .and_then(|message| thread_proposal_list(ctx, &message.thread_proposals));
        let trailing = (at + 1 == count).then(|| after_messages(ctx, chat));
        match (proposals, trailing) {
            (Some(proposals), Some(trailing)) => Some(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
                    .child(proposals)
                    .child(trailing),
            ),
            (Some(proposals), None) => Some(proposals),
            (None, Some(trailing)) => Some(trailing),
            (None, None) => None,
        }
    };
    let empty = if count == 0 {
        let mut intro = Element::column(Role::Region)
            .with_test_id("plan-side-empty")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .gap(8.0)
                    .padding(Edges::xy(18.0, 20.0))
                    .align(Align::Start)
                    .shrink(0.0),
            )
            .child(label(
                "Ask about this part of the plan",
                tokens.size_base,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(paragraph(
                "Edits stay on this tab until you merge them into the plan.",
                tokens.size_xs,
                tokens.text_secondary,
                1.4,
            ));
        if chat.status == "open" {
            let chip_bg = match tokens.theme {
                ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.03),
                ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.03),
            };
            let mut chips = Element::column(Role::Region)
                .with_style(LayoutStyle::column().gap(6.0).align(Align::Start).shrink(0.0));
            for (index, prompt) in [
                "Explain the trade-offs of this part",
                "Refine this section in the plan",
            ]
            .into_iter()
            .enumerate()
            {
                let chip_id = format!("plan-side-starter-{index}");
                let hovered = ctx.is_hovered(&chip_id);
                chips = chips.child(
                    Element::row(Role::Button)
                        .with_test_id(&chip_id)
                        .with_label(prompt)
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(10.0, 5.0))
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_background(if hovered {
                            tokens.bg_surface_hover
                        } else {
                            chip_bg
                        })
                        .with_border(Border::new(
                            1.0,
                            if hovered {
                                tokens.border_medium
                            } else {
                                tokens.border_subtle
                            },
                        ))
                        .with_radius(999.0)
                        .with_action(
                            CardsAction::UseSideChatStarter {
                                decision_id: chat.decision_id.clone(),
                                chat_id: chat.id.clone(),
                                prompt: prompt.to_string(),
                            }
                            .into(),
                        )
                        .with_focusable(true)
                        .with_focused(ctx.is_focused(&chip_id))
                        .with_cursor(CursorKind::Pointer)
                        .child(label(
                            prompt,
                            tokens.size_xs,
                            FontWeight::Medium,
                            if hovered {
                                tokens.text_strong
                            } else {
                                tokens.text_secondary
                            },
                        )),
                );
            }
            intro = intro.child(chips);
        }
        intro.child(after_messages(ctx, chat))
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
        let quote_underline = match tokens.theme {
            ThemeMode::Dark => Color::from_rgba8(217, 155, 82, 199),
            ThemeMode::Light => Color::from_rgba8(158, 101, 29, 173),
        };
        let strip_bg = match tokens.theme {
            ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.02),
            ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.02),
        };
        body = body
            .child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::xy(18.0, 10.0))
                            .gap(6.0)
                            .shrink(0.0),
                    )
                    .with_background(strip_bg)
                    .child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .w_full()
                                    .align(Align::Center)
                                    .gap(8.0)
                                    .shrink(0.0),
                            )
                            .child(label(
                                heading,
                                11.0,
                                FontWeight::Medium,
                                tokens.text_secondary,
                            ))
                            .child(spacer())
                            .child({
                                let view_id = "plan-side-view-in-plan";
                                let hovered = ctx.is_hovered(view_id);
                                let fg = if hovered {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                };
                                Element::row(Role::Button)
                                    .with_test_id(view_id)
                                    .with_label(format!("View {heading} in plan"))
                                    .with_tooltip("Jump to this section in the plan")
                                    .with_style(
                                        LayoutStyle::row()
                                            .align(Align::Center)
                                            .gap(4.0)
                                            .shrink(0.0),
                                    )
                                    .with_action(
                                        CardsAction::ViewInPlan {
                                            decision_id: chat.decision_id.clone(),
                                            heading: chat.section_heading.clone(),
                                        }
                                        .into(),
                                    )
                                    .with_focusable(true)
                                    .with_focused(ctx.is_focused(view_id))
                                    .with_cursor(CursorKind::Pointer)
                                    .child(label("View in plan", 11.0, FontWeight::Medium, fg))
                                    .child(Element::icon(IconKind::ArrowUpRight, fg, 11.0))
                            }),
                    )
                    .child(
                        Element::column(Role::Region)
                            .with_test_id("plan-side-quote")
                            .with_tooltip("⌘+Click to jump to section")
                            .on_cmd_click(
                                roger_core::ChatsAction::JumpToQuote {
                                    quote: chat.highlight_text.clone(),
                                    region: None,
                                    decision_id: Some(chat.decision_id.clone()),
                                    artifact_id: None,
                                    heading: chat.section_heading.clone(),
                                }
                                .into(),
                            )
                            .with_style(
                                LayoutStyle::column()
                                    .w_full()
                                    .min_w(0.0)
                                    .align(Align::Start)
                                    .shrink(0.0),
                            )
                            .child(
                                Element::column(Role::Region)
                                    .with_style(
                                        LayoutStyle::column()
                                            .max_w_full()
                                            .min_w(0.0)
                                            .shrink(0.0),
                                    )
                                    .child(
                                        roger_kit::paragraph(
                                            format!("“{}”", chat.highlight_text),
                                            12.0,
                                            tokens.text_primary,
                                            1.45,
                                        )
                                        .max_lines(4),
                                    )
                                    .child(
                                        Element::container(Role::Region)
                                            .with_style(
                                                LayoutStyle::default().w_full().h(1.5).shrink(0.0),
                                            )
                                            .with_background(quote_underline),
                                    ),
                            ),
                    ),
            )
            .child(divider(tokens));
    }
    let retry = ctx.state.can_retry_reply(&target).then(|| {
        roger_core::ChatsAction::RetryStream {
            target: target.clone(),
        }
        .into()
    });
    let live_proposals = chats
        .live_proposals
        .get(&target.key())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let live_below = || thread_proposal_list(ctx, live_proposals);
    body.child(transcript(
        ctx,
        Transcript {
            id: format!("plan-side:{}", chat.id),
            kind: Kind::Chat,
            task_id: Some(&chat.task_id),
            chat_id: None,
            entries,
            live: ctx.state.shown_reply(&target),
            error: chats.reply_error(&target),
            retry,
            empty,
            below: Some(&below),
            live_below: (!live_proposals.is_empty()).then_some(&live_below),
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
    let replying = chat.working || ctx.state.features.chats.live_reply(&target).is_some();
    let props = Composer {
        field: &field,
        draft: &key,
        value: drafts.get(&key).map_or("", String::as_str),
        placeholder: "Ask a question or edit this section…",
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
    Element::column(Role::Region)
        .with_test_id("plan-side-composer")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(10.0, 18.0, 8.0, 18.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .child(box_composer(ctx, &props))
        .child(side_model_row(ctx, chat, replying))
}

fn side_model_row(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat, replying: bool) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let models = state.features.settings.models.as_ref();
    let task = state.task_by_id(&chat.task_id);
    let task_agent = task.map_or("", |task| task.agent_id.as_str());
    let task_model = task.map_or("", |task| task.model.as_str());
    let current = chat.model_override.as_deref().unwrap_or_default();
    let named = |id: &str, fallback: &str| {
        let label = format_task_model_label(id, models);
        if label.is_empty() {
            fallback.to_string()
        } else {
            label
        }
    };
    let (fast_agent, fast) = state.settings.as_ref().map_or(("", ""), |settings| {
        let chat_fast = settings.orchestration_chat_fast_model.trim();
        if chat_fast.is_empty() {
            (
                settings.orchestration_easy_agent.trim(),
                settings.orchestration_easy_model.trim(),
            )
        } else {
            (settings.orchestration_chat_fast_agent.trim(), chat_fast)
        }
    });
    let families = build_unified_model_families(
        models,
        &state.agents,
        state.features.settings.integrations.as_ref(),
    );
    let effort_picker = resolve_side_chat_effort_picker(
        current,
        task_agent,
        task_model,
        fast_agent,
        fast,
        &families,
    );
    let task_label = named(task_model, "Default");
    let fast_label = named(fast, "Sub model");
    let display = resolve_side_chat_model_display(current, &[], &task_label, &fast_label, models);
    let model_label = if effort_picker.is_some() {
        strip_effort_label_suffix(&display.label)
    } else {
        display.label.clone()
    };
    let disabled = chat.status != "open" || replying;
    let button_id = "plan-side-model-button";
    let menu_id = "plan-side-model-menu";
    let hovered = !disabled && ctx.is_hovered(button_id);
    let mut trigger = Element::row(Role::Button)
        .with_test_id(button_id)
        .with_label(format!("Model: {model_label}"))
        .with_tooltip(display.title)
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: menu_id.into(),
            anchor: AnchorTo::Node(button_id.into()),
        }))
        .with_focusable(true)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_radius(6.0)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(7.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .children(brand_logo(display.brand, 12.0, tokens))
        .child(label(
            model_label,
            11.0,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        ));
    if let Some(tag) = display.tag {
        trigger = trigger.child(label(tag, 10.5, FontWeight::Regular, tokens.text_muted));
    }
    trigger = trigger.child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 12.0));
    if hovered {
        trigger = trigger.with_background(tokens.bg_surface_hover);
    }
    if disabled {
        trigger = trigger.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).gap(6.0))
        .child(trigger);
    if let Some(picker) = &effort_picker {
        row = row.children(side_chat_effort_controls(
            ctx,
            "plan-side-effort-button",
            "plan-side-effort-menu",
            "plan-side-effort",
            picker,
            disabled,
            |value| {
                UiAction::run(PlanCommand::SetSideChatModel {
                    decision_id: chat.decision_id.clone(),
                    chat_id: chat.id.clone(),
                    body: PatchSideChatModelBody {
                        model_override: Some(value),
                    },
                })
            },
        ));
    }
    if ctx.ui.popovers.anchor(menu_id).is_none() {
        return row;
    }
    let options = build_side_chat_model_options(
        &families,
        &task_label,
        &fast_label,
        !fast.is_empty(),
        current,
        models,
    );
    row = row.children(side_chat_model_popover(
        ctx,
        menu_id,
        options,
        current,
        |value| format!("plan-side-model-{value}"),
        |value| {
            UiAction::run(PlanCommand::SetSideChatModel {
                decision_id: chat.decision_id.clone(),
                chat_id: chat.id.clone(),
                body: PatchSideChatModelBody {
                    model_override: Some(value).filter(|value| !value.is_empty()),
                },
            })
        },
    ));
    row
}

fn footer(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let tokens = ctx.tokens;
    let replying = chat.working
        || ctx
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
    let count = active_edit_count(chat);
    let mut footer = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .padding(Edges::xy(18.0, 11.0))
            .gap(8.0)
            .align(Align::Center)
            .shrink(0.0),
    );
    if merged {
        footer = footer.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
                .child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                        .with_background(tokens.success)
                        .with_radius(3.0),
                )
                .child(label(
                    "Merged into plan",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                )),
        );
    } else if chat.applied_live {
        let mut status = Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0));
        if count > 0 {
            status = status.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                    .with_background(tokens.success)
                    .with_radius(3.0),
            );
        }
        status = status.child(label(
            format!("{count} applied inline"),
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ));
        footer = footer.child(status);
    } else if count > 0 {
        let noun = if count == 1 { "edit" } else { "edits" };
        footer = footer.child(label(
            format!("{count} live {noun} on this tab"),
            11.0,
            FontWeight::Regular,
            tokens.text_secondary,
        ));
    }
    let busy = ctx.state.is_loading(discard.clone());
    if merged {
        return footer.child(spacer()).child(sm_action_button(
            ctx,
            "plan-side-close-tab",
            "Close tab",
            ButtonVariant::Secondary,
            None,
            CardsAction::ShowSideChat {
                decision_id: chat.decision_id.clone(),
                chat_id: None,
            }
            .into(),
            false,
        ));
    }
    if chat.applied_live {
        let revert = PlanCommand::RevertSideChat {
            decision_id: chat.decision_id.clone(),
            chat_id: chat.id.clone(),
        };
        let settle = PlanCommand::SettleSideChat {
            decision_id: chat.decision_id.clone(),
            chat_id: chat.id.clone(),
            settled: true,
        };
        let revert_blocked = replying || ctx.state.is_loading(revert.clone());
        let done_blocked = replying || ctx.state.is_loading(settle.clone());
        let actions = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
            .child(sm_action_button(
                ctx,
                "plan-side-revert",
                "Revert",
                ButtonVariant::Ghost,
                None,
                UiAction::run(revert),
                revert_blocked,
            ))
            .child(sm_action_button(
                ctx,
                "plan-side-done",
                "Done",
                ButtonVariant::Primary,
                None,
                UiAction::run(settle),
                done_blocked,
            ));
        return footer.child(spacer()).child(actions);
    }
    let merge = PlanCommand::MergeSideChat {
        decision_id: chat.decision_id.clone(),
        chat_id: chat.id.clone(),
    };
    let blocked = replying || active_edit_count(chat) == 0 || ctx.state.is_loading(merge.clone());
    let actions = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(6.0).shrink(0.0))
        .child(sm_action_button(
            ctx,
            "plan-side-discard",
            "Discard",
            ButtonVariant::Ghost,
            None,
            UiAction::run(discard),
            busy,
        ))
        .child(sm_action_button(
            ctx,
            "plan-side-merge",
            "Merge into plan",
            ButtonVariant::Primary,
            None,
            UiAction::run(merge),
            blocked,
        ));
    footer.child(spacer()).child(actions)
}

fn has_draft(chat: &OrchPlanSideChat) -> bool {
    !chat.applied_live
        && chat.status == "open"
        && (active_edit_count(chat) > 0
            || chat.draft_spec_markdown.is_some()
            || chat.draft_questions.is_some())
}

fn side_topbar(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat) -> Element {
    let tokens = ctx.tokens;
    let chats = side_chats_for_decision(
        &ctx.state.features.chats.plan_side_chats,
        &chat.decision_id,
    );
    let area = scroll_scope(
        scroll_area(ctx.ui, "plan-side-tabs", tokens),
        ctx.ui,
        chat.decision_id.as_str(),
    );
    let mut tabs = scroll_into_view(
        scroll_axis(area, ScrollAxis::Horizontal),
        format!("plan-side-tab-{}", chat.id),
    )
        .with_role(Role::TabList)
        .with_label("Plan side chats")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(10.0)
                .align(Align::Stretch)
                .clip(),
        );
    if let Some(scroll) = tabs.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }
    for tab in chats {
        let selected = tab.id == chat.id;
        let test_id = format!("plan-side-tab-{}", tab.id);
        let hovered = ctx.is_hovered(&test_id);
        let fg = if selected {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(if selected {
                tokens.accent_color
            } else {
                Color::TRANSPARENT
            });
        let mut label_row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .align(Align::Center)
                    .gap(6.0)
                    .min_w(0.0)
                    .shrink(1.0)
                    .clip(),
            );
        if tab.working {
            label_row = label_row.child(Element::icon(IconKind::Loader2, tokens.accent_text, 11.0));
        } else if let Some(dot_color) = if tab.error.is_some() {
            Some(tokens.danger)
        } else if active_edit_count(tab) > 0 {
            Some(if tab.applied_live {
                tokens.success
            } else {
                tokens.spark
            })
        } else if tab.status == "merged" {
            Some(tokens.success)
        } else {
            None
        } {
            label_row = label_row.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                    .with_background(dot_color)
                    .with_radius(3.0),
            );
        }
        label_row = label_row.child(
            label(
                tab.title.as_str(),
                11.0,
                if selected {
                    FontWeight::SemiBold
                } else {
                    FontWeight::Medium
                },
                fg,
            )
            .ellipsis(),
        );
        let mut tab_el = Element::column(Role::Tab)
            .with_test_id(&test_id)
            .with_label(tab.title.clone())
            .with_selected(selected)
            .with_action(
                CardsAction::ShowSideChat {
                    decision_id: chat.decision_id.clone(),
                    chat_id: Some(tab.id.clone()),
                }
                .into(),
            )
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(10.0, 2.0, 0.0, 2.0))
                    .gap(8.0)
                    .align(Align::Stretch)
                    .shrink(0.0)
                    .clip(),
            )
            .child(label_row)
            .child(underline);
        tab_el.style.max_width = Dim::Px(156.0);
        tabs = tabs.child(tab_el);
    }
    let close = icon_button(
        ctx,
        "plan-reply-home",
        "Close side chat",
        IconKind::X,
        CardsAction::ShowSideChat {
            decision_id: chat.decision_id.clone(),
            chat_id: None,
        }
        .into(),
    );
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(40.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 18.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(tabs)
        .child(close)
}

fn toolbar(ctx: &RenderCtx<'_>, chat: &OrchPlanSideChat, shown: SidePlanView) -> Option<Element> {
    if !has_draft(chat) {
        return None;
    }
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
    let chatting = shown == SidePlanView::Chat;
    let mut bar = row(6.0)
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
    Some(bar)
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
    let mut body = scroll_scope(
        scroll_area(ctx.ui, "plan-side-draft", tokens),
        ctx.ui,
        format!("{}:{}", chat.id, plan.is_branch_preview),
    )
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
    let show_footer = chat.applied_live || active_edit_count(chat) > 0 || chat.status == "merged";
    let mut col = Element::column(Role::Region)
        .with_test_id("plan-split-side")
        .with_label("Plan side chat")
        .with_style(LayoutStyle::column().min_w(0.0).min_h(0.0).clip())
        .child(side_topbar(ctx, chat))
        .child(divider(ctx.tokens))
        .children(toolbar(ctx, chat, shown))
        .child(body)
        .child(divider(ctx.tokens))
        .child(composer(ctx, chat));
    if show_footer {
        col = col.child(divider(ctx.tokens)).child(footer(ctx, chat));
    }
    col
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
        side.style.flex_grow = 2.0;
        let mut split = Element::column(Role::Region).with_style(LayoutStyle::column());
        split.style.height = Dim::Px(ctx.viewport.height);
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
    split.style.flex_grow = 1.0;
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
                "Approve base plan",
                ButtonVariant::Secondary,
                None,
                approve,
                false,
            ))
            .child(action_button(
                ctx,
                "plan-unmerged-merge",
                "Merge all & approve",
                ButtonVariant::Primary,
                None,
                CardsAction::MergeSideChats(decision.id.clone()).into(),
                false,
            )),
    )
}
