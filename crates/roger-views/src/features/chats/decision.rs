use super::{thread_proposal_list, transcript, Entry, Kind, Transcript};
use crate::features::cards::box_composer;
use crate::features::composer::{Composer, Stop};
use crate::features::widgets::{loading, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, ChatsAction, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, OutcomeApply,
    Role, SubmitKey, TextAlign, TextStyle, ThemeMode, UiAction,
};
use roger_kit::{badge, divider, label, text_field, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchDecisionChatMessage, StreamTarget};
use roger_state::features::chats::{discussion_target, DiscussionScope, OUTCOME_FIELD};
use roger_state::fields::chat_field;
use roger_state::logic::plan::decision_chat::{DecisionChatReply, DecisionOutcomeMode};
use roger_state::logic::plan::plan_card::PLAN_OTHER_OPTION_ID;
use roger_state::logic::threads::status_ref_text::strip_status_refs;

const STARTERS: [&str; 3] = [
    "Compare the main trade-offs between these options",
    "Verify the relevant details in the codebase read-only",
    "Are there any edge cases I should watch out for?",
];

struct Pane<'a> {
    decision_id: &'a str,
    question_id: Option<String>,
    scope: DiscussionScope<'a>,
    target: StreamTarget,
}

pub fn decision_chat(ctx: &RenderCtx<'_>, decision_id: &str) -> Element {
    let state = ctx.state;
    let question_id = state
        .discussed()
        .filter(|(shown, _)| shown == decision_id)
        .and_then(|(_, question_id)| question_id);
    let Some(scope) = state.discussion_scope(decision_id, question_id.as_deref()) else {
        return loading(ctx, "dchat-loading", "Loading decision chat…");
    };
    let target = discussion_target(decision_id, question_id.as_deref());
    let pane = Pane {
        decision_id,
        question_id,
        scope,
        target,
    };
    let title = format!("Decision chat for {}", pane.scope.label);
    Element::column(Role::Region)
        .with_test_id("decision-discuss-pane")
        .with_label(title)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .shrink(1.0)
                .clip(),
        )
        .child(topbar(ctx, &pane))
        .child(divider(ctx.tokens))
        .child(context(ctx, &pane))
        .child(divider(ctx.tokens))
        .child(messages(ctx, &pane))
        .child(divider(ctx.tokens))
        .child(footer(ctx, &pane))
}

pub fn discuss_button(ctx: &RenderCtx<'_>, test_id: &str, decision_id: &str) -> Element {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let question_id = state
        .decision_by_id(decision_id)
        .filter(|decision| !decision.questions.is_empty())
        .map(|decision| state.current_question_id(decision));
    let asked = question_id.unwrap_or_default();
    let messages = state.decision_chats.get(decision_id).into_iter().flatten();
    let said = messages
        .filter(|message| message.question_id == asked)
        .count();
    let scope = state.discussion_scope(decision_id, question_id);
    let tooltip = scope.map_or_else(String::new, |scope| {
        format!("Open full-card chat for {}", scope.label)
    });
    let open = state.decision_discuss_open;
    let hovered = ctx.is_hovered(test_id);
    let (bg, border, fg) = if open {
        (tokens.accent_soft, tokens.accent_border, tokens.accent_text)
    } else if hovered {
        (tokens.bg_surface_hover, tokens.border_medium, tokens.text_strong)
    } else {
        (Color::TRANSPARENT, tokens.border_subtle, tokens.text_secondary)
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label("Discuss")
        .with_tooltip(tooltip)
        .with_action(UiAction::ToggleDecisionDiscuss)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(10.0, 4.0))
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(6.0)
        .child(Element::icon(IconKind::MessageSquare, fg, 12.0))
        .child(label("Discuss", 11.0, FontWeight::Medium, fg));
    if said > 0 {
        button = button.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().px(5.0).align(Align::Center).shrink(0.0))
                .with_background(if open {
                    tokens.accent_color.with_alpha(0.28)
                } else {
                    tokens.bg_selected
                })
                .with_radius(999.0)
                .child(Element::text(
                    said.to_string(),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 10.5,
                        weight: FontWeight::Medium,
                        line_height: 1.45,
                        color: if open { tokens.text_strong } else { fg },
                        align: TextAlign::Center,
                        wrap: false,
                    },
                )),
        );
    }
    button
}

impl Pane<'_> {
    fn ids(&self) -> (String, Option<String>) {
        (self.decision_id.to_string(), self.question_id.clone())
    }
}

fn row() -> LayoutStyle {
    LayoutStyle::row().align(Align::Center).gap(8.0)
}

fn topbar(ctx: &RenderCtx<'_>, pane: &Pane<'_>) -> Element {
    let tokens = ctx.tokens;
    let back_hovered = ctx.is_hovered("dchat-back");
    let back_fg = if back_hovered {
        tokens.text_strong
    } else {
        tokens.text_primary
    };
    let back = Element::row(Role::Button)
        .with_test_id("dchat-back")
        .with_label("Back to decision")
        .with_action(UiAction::ToggleDecisionDiscuss)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(9.0, 4.0))
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(if back_hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(
            1.0,
            if back_hovered {
                tokens.border_medium
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(6.0)
        .child(Element::icon(IconKind::ArrowLeft, back_fg, 13.0))
        .child(label("Back to decision", 11.0, FontWeight::Medium, back_fg));
    let scope_pill = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(7.0, 2.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_selected)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
        .child(label(
            format!("{} · Read-only", pane.scope.label),
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    let heading = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .align(Align::Center)
                .gap(7.0)
                .grow(1.0)
                .min_w(0.0),
        )
        .child(label(
            "Decision Chat",
            11.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(scope_pill);
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(22.0, 10.0))
                .align(Align::Center)
                .gap(10.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_chat)
        .child(back)
        .child(heading)
        .children(controls(ctx, pane))
}

fn controls(ctx: &RenderCtx<'_>, pane: &Pane<'_>) -> Option<Element> {
    let chats = &ctx.state.features.chats;
    let (decision_id, question_id) = pane.ids();
    if chats.live_reply(&pane.target).is_some() {
        let stop = small_button(
            ctx,
            "dchat-stop",
            "Stop",
            ButtonVariant::Secondary,
            Some(IconKind::Square),
            UiAction::StopStream(pane.target.clone()),
        );
        return Some(stop.with_tooltip("Stop generating"));
    }
    let view = ctx
        .state
        .discussion(pane.decision_id, pane.question_id.as_deref());
    let clearing = view.is_some_and(|view| view.clearing);
    if clearing || view.is_some_and(|view| view.clear_armed_ms.is_some()) {
        let confirm = ChatsAction::ClearDiscussion {
            decision_id,
            question_id,
        };
        let history = small_button(
            ctx,
            "dchat-clear-confirm",
            if clearing {
                "Clearing…"
            } else {
                "Clear history"
            },
            ButtonVariant::Danger,
            None,
            confirm.into(),
        )
        .with_disabled(clearing);
        let group = Element::row(Role::Region)
            .with_label("Confirm clear decision chat")
            .with_style(row().shrink(0.0))
            .child(history)
            .child(small_button(
                ctx,
                "dchat-clear-cancel",
                "Cancel",
                ButtonVariant::Secondary,
                None,
                ChatsAction::CancelClearDiscussion.into(),
            ));
        return Some(group);
    }
    saved(ctx, pane).next()?;
    let arm = ChatsAction::AskClearDiscussion {
        decision_id,
        question_id,
    };
    let clear = small_button(
        ctx,
        "dchat-clear",
        "Clear chat",
        ButtonVariant::Ghost,
        Some(IconKind::Trash2),
        arm.into(),
    );
    Some(clear.with_tooltip("Clear this decision chat and reset its context"))
}

fn context(ctx: &RenderCtx<'_>, pane: &Pane<'_>) -> Element {
    let tokens = ctx.tokens;
    let (decision_id, question_id) = pane.ids();
    let expanded = ctx
        .state
        .discussion(pane.decision_id, pane.question_id.as_deref())
        .is_some_and(|view| view.context_expanded);
    let toggle = ChatsAction::ToggleDiscussionContext {
        decision_id,
        question_id,
    };
    let action = if expanded {
        "Hide options"
    } else {
        "Show options"
    };
    let prompt = pane.scope.prompt;
    let chevron = if expanded {
        IconKind::ChevronDown
    } else {
        IconKind::ChevronRight
    };
    let glass_bg = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.025),
        ThemeMode::Light => Color::rgba(1.0, 1.0, 1.0, 0.84),
    };
    let toggle_hovered = ctx.is_hovered("dchat-context-toggle");
    let header = Element::row(Role::Button)
        .with_test_id("dchat-context-toggle")
        .with_label(format!("Question: {prompt} {action}"))
        .with_value(if expanded { "expanded" } else { "collapsed" })
        .with_action(toggle.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(6.0),
        )
        .child(Element::icon(chevron, tokens.text_muted, 13.0))
        .child(label(
            "Question:",
            11.0,
            FontWeight::Medium,
            tokens.text_muted,
        ))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().grow(1.0).min_w(0.0))
                .child(label(prompt, 11.0, FontWeight::Medium, tokens.text_primary).ellipsis()),
        )
        .child(label(
            action,
            11.0,
            FontWeight::Regular,
            if toggle_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    let mut block = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 9.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .with_background(glass_bg)
        .child(header);
    if expanded {
        block = block.child(divider(tokens)).child(options(ctx, pane));
    }
    block
}

fn options(ctx: &RenderCtx<'_>, pane: &Pane<'_>) -> Element {
    let tokens = ctx.tokens;
    let (current, _) = ctx
        .state
        .discussion_answer(pane.decision_id, pane.question_id.as_deref());
    let line = |index: usize, text: String, recommended: bool, id: &str| {
        let selected = current.as_deref() == Some(id);
        let mut line = Element::row(Role::Region)
            .with_test_id(format!("dchat-option-{id}"))
            .with_label(text.clone())
            .with_style(row().w_full())
            .child(text_line(
                format!("{index}."),
                tokens.size_xs,
                tokens.text_muted,
            ))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().grow(1.0).min_w(0.0))
                    .child(wrapped(text, tokens.size_sm, tokens.text_primary)),
            );
        if recommended {
            line = line.child(badge("Recommended", Tone::Accent, tokens));
        }
        if selected {
            line = line.child(badge("Selected", Tone::Success, tokens));
        }
        line
    };
    let listed = pane.scope.options.iter().enumerate().map(|(index, option)| {
        let text = option.label.clone();
        line(index + 1, text, option.recommended, &option.id)
    });
    let other = pane.scope.allow_custom.then(|| {
        line(
            pane.scope.options.len() + 1,
            "Something else (custom direction)".to_string(),
            false,
            PLAN_OTHER_OPTION_ID,
        )
    });
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(4.0)
                .padding(Edges::new(0.0, 10.0, 8.0, 28.0)),
        )
        .children(listed.chain(other))
}

fn saved<'a>(
    ctx: &RenderCtx<'a>,
    pane: &'a Pane<'_>,
) -> impl Iterator<Item = &'a OrchDecisionChatMessage> {
    let question_id = pane.question_id.as_deref().unwrap_or_default();
    ctx.state
        .decision_chats
        .get(pane.decision_id)
        .into_iter()
        .flatten()
        .filter(move |message| message.question_id == question_id)
}

fn messages(ctx: &RenderCtx<'_>, pane: &Pane<'_>) -> Element {
    let chats = &ctx.state.features.chats;
    let saved: Vec<&OrchDecisionChatMessage> = saved(ctx, pane).collect();
    let live = ctx.state.shown_reply(&pane.target);
    let loaded = ctx.state.connection.is_demo()
        || ctx.state.decision_chats.contains_key(pane.decision_id);
    let entries = saved.iter().map(|message| {
        let proposed = chats.proposals.get(&message.id);
        Entry {
            id: &message.id,
            user: message.role == "user",
            content: proposed.map_or(&message.content, |reply| &reply.body_markdown),
            attachments: &message.attachments,
            tool_calls: &message.tool_calls,
        }
    });
    let below = |index: usize| {
        let message = saved.get(index)?;
        let outcome = chats
            .proposals
            .get(&message.id)
            .and_then(|reply| proposal(ctx, pane, &message.id, reply));
        let threads = thread_proposal_list(ctx, &message.thread_proposals);
        match (outcome, threads) {
            (Some(outcome), Some(threads)) => Some(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
                    .child(outcome)
                    .child(threads),
            ),
            (Some(outcome), None) => Some(outcome),
            (None, Some(threads)) => Some(threads),
            (None, None) => None,
        }
    };
    let live_proposals = chats
        .live_proposals
        .get(&pane.target.key())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let live_below = || thread_proposal_list(ctx, live_proposals);
    let empty = if loaded {
        invitation(ctx, pane)
    } else {
        loading(ctx, "dchat-loading", "Loading decision chat…")
    };
    let retry = ctx.state.can_retry_reply(&pane.target).then(|| {
        ChatsAction::RetryStream {
            target: pane.target.clone(),
        }
        .into()
    });
    transcript(
        ctx,
        Transcript {
            id: format!("dchat:{}", pane.target.key()),
            kind: Kind::Decision,
            task_id: ctx
                .state
                .decision_by_id(pane.decision_id)
                .map(|decision| decision.task_id.as_str()),
            chat_id: None,
            entries: entries.collect(),
            live,
            error: chats.reply_error(&pane.target),
            retry,
            empty,
            below: Some(&below),
            live_below: (!live_proposals.is_empty()).then_some(&live_below),
        },
    )
}

fn invitation(ctx: &RenderCtx<'_>, pane: &Pane<'_>) -> Element {
    let tokens = ctx.tokens;
    let starter_chip = |index: usize, text: &str| {
        let id = format!("dchat-starter-{index}");
        let hovered = ctx.is_hovered(&id);
        let fill = ChatsAction::UseStarter {
            target: pane.target.clone(),
            text: text.to_string(),
        };
        Element::row(Role::Button)
            .with_test_id(&id)
            .with_label(text)
            .with_action(fill.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(11.0, 5.0))
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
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
            .child(label(
                text,
                11.0,
                FontWeight::Regular,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_secondary
                },
            ))
    };
    let row1 = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(starter_chip(0, STARTERS[0]))
        .child(starter_chip(1, STARTERS[1]));
    let row2 = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(starter_chip(2, STARTERS[2]));
    Element::column(Role::Region)
        .with_test_id("dchat-empty")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(12.0, 18.0))
                .gap(9.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(label(
            format!("Discuss {} without leaving this card", pane.scope.label),
            13.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(
            Element::text(
                "Ask trade-off questions or verify repository details read-only. This never edits \
                 files or resolves the decision until you apply an outcome.",
                TextStyle {
                    font: FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Regular,
                    line_height: 1.5,
                    color: tokens.text_secondary,
                    align: TextAlign::Center,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().max_w(460.0)),
        )
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .gap(6.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .child(row1)
                .child(row2),
        )
}

fn hint(reply: &DecisionChatReply, allow_custom: bool) -> Option<String> {
    let outcome = reply.outcome.as_ref()?;
    let target = match (outcome.mode, outcome.option_label.as_deref()) {
        (DecisionOutcomeMode::Option, Some(label)) => strip_status_refs(label),
        (DecisionOutcomeMode::Custom, _) if allow_custom => "Something else".into(),
        _ => "Decision note".into(),
    };
    Some(format!("Maps to: {target}"))
}

fn proposal(
    ctx: &RenderCtx<'_>,
    pane: &Pane<'_>,
    message_id: &str,
    reply: &DecisionChatReply,
) -> Option<Element> {
    let tokens = ctx.tokens;
    let summary = reply.outcome.as_ref().map_or("", |o| o.summary.as_str());
    if summary.is_empty() && reply.fallback_summary.is_empty() {
        return None;
    }
    let editing = ctx
        .state
        .discussion(pane.decision_id, pane.question_id.as_deref())
        .is_some_and(|view| view.editing.as_deref() == Some(message_id));
    let actions = if editing {
        edit_box(ctx, pane, message_id)
    } else {
        choices(ctx, pane, message_id, reply.outcome.is_some())
    };
    let Some(hint) = hint(reply, pane.scope.allow_custom) else {
        return Some(actions);
    };
    let head = Element::row(Role::Region)
        .with_style(row().w_full().justify(Justify::SpaceBetween))
        .child(label(
            "Suggested outcome",
            tokens.size_xs,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(text_line(hint, tokens.size_xs, tokens.text_secondary));
    let mut card = Element::column(Role::Region)
        .with_test_id(format!("dchat-outcome-{message_id}"))
        .with_label("Suggested outcome")
        .with_style(LayoutStyle::column().w_full().gap(8.0).p(10.0))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(10.0)
        .child(head);
    if !summary.is_empty() {
        card = card.child(wrapped(
            summary.to_string(),
            tokens.size_sm,
            tokens.text_primary,
        ));
    }
    Some(card.child(actions))
}

fn apply_action(pane: &Pane<'_>, message_id: &str, apply: OutcomeApply) -> UiAction {
    let (decision_id, question_id) = pane.ids();
    ChatsAction::ApplyOutcome {
        decision_id,
        question_id,
        message_id: message_id.to_string(),
        apply,
    }
    .into()
}

fn choices(ctx: &RenderCtx<'_>, pane: &Pane<'_>, message_id: &str, proposed: bool) -> Element {
    let (first, rest) = if proposed {
        (ButtonVariant::Primary, ButtonVariant::Secondary)
    } else {
        (ButtonVariant::Secondary, ButtonVariant::Ghost)
    };
    let button = |name: &str, text: &str, variant, icon, action| {
        let id = format!("dchat-{name}-{message_id}");
        small_button(ctx, &id, text, variant, icon, action)
    };
    let apply = |name: &str, text: &str, variant, icon, kind| {
        button(name, text, variant, icon, apply_action(pane, message_id, kind))
    };
    let (decision_id, question_id) = pane.ids();
    let edit = ChatsAction::EditOutcome {
        decision_id,
        question_id,
        message_id: message_id.to_string(),
    };
    let custom = pane
        .scope
        .allow_custom
        .then(|| apply("custom", "Use as custom", rest, None, OutcomeApply::Custom));
    action_row()
        .child(apply(
            "apply",
            "Apply to decision",
            first,
            Some(IconKind::CornerDownLeft),
            OutcomeApply::Smart,
        ))
        .children(custom)
        .child(apply("note", "Add to note", rest, None, OutcomeApply::Note))
        .child(button(
            "edit",
            "Edit…",
            ButtonVariant::Ghost,
            Some(IconKind::Edit),
            edit.into(),
        ))
}

fn action_row() -> Element {
    Element::row(Role::Region).with_style(row().w_full().gap(6.0))
}

fn edit_box(ctx: &RenderCtx<'_>, pane: &Pane<'_>, message_id: &str) -> Element {
    let tokens = ctx.tokens;
    let value = ctx.state.field_text(OUTCOME_FIELD);
    let blank = value.trim().is_empty();
    let field = text_field(
        ctx.ui,
        OUTCOME_FIELD,
        FieldProps {
            value: Some(value),
            lines: 3..=6,
            submit_key: SubmitKey::CmdEnter,
            on_submit: Some(apply_action(pane, message_id, OutcomeApply::Smart)),
            spellcheck: true,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label("Edit outcome before applying")
    .with_style(LayoutStyle::default().w_full());
    let apply = |name: &str, text: &str, variant, icon, kind| {
        let id = format!("dchat-{name}-{message_id}");
        let action = apply_action(pane, message_id, kind);
        small_button(ctx, &id, text, variant, icon, action).with_disabled(blank)
    };
    let custom = pane.scope.allow_custom.then(|| {
        let variant = ButtonVariant::Secondary;
        apply("custom-edited", "Use as custom", variant, None, OutcomeApply::Custom)
    });
    let buttons = action_row()
        .child(apply(
            "apply-edited",
            "Apply edited",
            ButtonVariant::Primary,
            Some(IconKind::CornerDownLeft),
            OutcomeApply::Smart,
        ))
        .children(custom)
        .child(apply(
            "note-edited",
            "Add to note",
            ButtonVariant::Secondary,
            None,
            OutcomeApply::Note,
        ))
        .child(small_button(
            ctx,
            "dchat-edit-cancel",
            "Cancel",
            ButtonVariant::Ghost,
            None,
            ChatsAction::CancelOutcomeEdit.into(),
        ));
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(6.0))
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().p(8.0))
                .with_background(tokens.bg_composer)
                .with_border(Border::new(1.0, tokens.border_medium))
                .with_radius(8.0)
                .child(field),
        )
        .child(buttons)
}

fn footer(ctx: &RenderCtx<'_>, pane: &Pane<'_>) -> Element {
    let state = ctx.state;
    let draft = pane.target.key();
    let field = chat_field(&pane.target);
    let value = state
        .features
        .chats
        .drafts
        .get(&draft)
        .map_or("", String::as_str);
    let placeholder = format!(
        "Ask about {} or verify repo details read-only…",
        pane.scope.label
    );
    let (decision_id, question_id) = pane.ids();
    let live = state.features.chats.live_reply(&pane.target);
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(22.0, 12.0))
                .shrink(0.0),
        )
        .child(box_composer(
            ctx,
            &Composer {
                field: &field,
                draft: &draft,
                value,
                placeholder: &placeholder,
                lines: 1..=6,
                submit: ChatsAction::SendDiscussion {
                    decision_id,
                    question_id,
                }
                .into(),
                send_label: "Ask",
                stop: live.map(|_| Stop {
                    label: "Stop generating",
                    action: UiAction::StopStream(pane.target.clone()),
                }),
                catch_all: true,
            },
        ))
}
