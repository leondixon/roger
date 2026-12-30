use super::deck::SideChatFit;
use super::plan_side_chats::beside;
use super::shell::{footer, prose, side_chat_tab_bar, CardButton, SideChatTab};
use super::terminal::machine_label;
use crate::features::widgets::{icon_button, loading};
use crate::main_view::RenderCtx;
use roger_core::{
    CardsAction, FontWeight, IconKind, Role, TerminalCardAction, UiAction,
};
use roger_kit::{divider, mono_line, scroll_area, status_dot, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{ActionState, TerminalCard};
use roger_state::features::cards::terminal::terminal_card_session_id;
use roger_state::features::cards::tool_fix::action_status;
use roger_state::DeckCard;

fn tone(card: &TerminalCard) -> Tone {
    match card.action_state {
        Some(ActionState::Succeeded) => Tone::Success,
        Some(ActionState::Failed { .. }) => Tone::Danger,
        Some(ActionState::NeedsPassword | ActionState::MayNeedInput) => Tone::Warning,
        Some(ActionState::Running) | None => Tone::Accent,
    }
}

fn title(card: &TerminalCard) -> &str {
    card.title
        .as_deref()
        .filter(|title| !title.trim().is_empty())
        .unwrap_or(&card.reason)
}

fn tab_title(card: &TerminalCard) -> String {
    match card.action_state {
        Some(ActionState::Running) | None => title(card).to_string(),
        _ => format!("{} · {}", title(card), action_status(card)),
    }
}

fn tab_bar(ctx: &RenderCtx<'_>, deck: &DeckCard, shown: &TerminalCard) -> Element {
    let tabs = ctx
        .state
        .action_tabs(deck)
        .into_iter()
        .map(|card| {
            let test_id = format!("action-tab-{}", card.id);
            SideChatTab {
                hovered: ctx.is_hovered(&test_id),
                test_id,
                title: tab_title(card),
                selected: card.id == shown.id,
                leading: Some(status_dot(tone(card), 7.0, ctx.tokens)),
                tooltip: true,
                max_width: 260.0,
                action: CardsAction::ShowActionTerminal(card.id.clone()).into(),
            }
        })
        .collect();
    let close = icon_button(
        ctx,
        "action-panel-close",
        "Close terminal panel",
        IconKind::X,
        CardsAction::CloseActionPanel(deck.id.clone()).into(),
    );
    side_chat_tab_bar(
        ctx,
        scroll_area(ctx.ui, "action-tabs", ctx.tokens),
        format!("action-tab-{}", shown.id),
        "Terminals for this card",
        tabs,
        vec![close],
        false,
    )
}

fn status_line(ctx: &RenderCtx<'_>, card: &TerminalCard) -> Element {
    let tokens = ctx.tokens;
    let status = match card.action_state {
        Some(ActionState::Failed {
            exit_code: Some(code),
        }) => format!("Failed with exit code {code}"),
        _ => action_status(card).to_string(),
    };
    let text = format!("{status} on {}", machine_label(card));
    let mut line = Element::column(Role::Status)
        .with_test_id("action-panel-status")
        .with_label(text.clone())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .px(18.0)
                .py(8.0)
                .gap(3.0)
                .shrink(0.0),
        )
        .child(prose(
            text,
            12.0,
            FontWeight::Medium,
            tone(card).colors(tokens).2,
        ));
    if let Some(command) = card.command.as_deref().filter(|c| !c.trim().is_empty()) {
        line = line.child(mono_line(format!("$ {command}"), 11.0, tokens.text_muted));
    }
    if let Some(error) = ctx.state.terminal_card_error(card) {
        line = line.child(prose(error, 12.0, FontWeight::Regular, tokens.danger));
    }
    line
}

fn controls(ctx: &RenderCtx<'_>, card: &TerminalCard) -> Option<Element> {
    let act = |action| -> UiAction {
        CardsAction::TerminalCard {
            card_id: card.id.clone(),
            action,
        }
        .into()
    };
    let free = !ctx.state.terminal_card_busy(&card.id);
    let buttons = match card.action_state? {
        ActionState::Succeeded => return None,
        ActionState::Failed { .. } => vec![
            CardButton::new("action-dismiss", "Close tab", act(TerminalCardAction::Dismiss))
                .variant(ButtonVariant::Ghost)
                .enabled(free)
                .build(ctx),
            CardButton::new("action-retry", "Try again", act(TerminalCardAction::Start))
                .variant(ButtonVariant::Primary)
                .icon(IconKind::RotateCw)
                .enabled(free)
                .build(ctx),
        ],
        _ => vec![CardButton::new("action-stop", "Stop", act(TerminalCardAction::End))
            .icon(IconKind::Square)
            .enabled(free)
            .build(ctx)],
    };
    Some(footer(Vec::new(), buttons))
}

fn panel(ctx: &RenderCtx<'_>, deck: &DeckCard, card: &TerminalCard) -> Element {
    let screen = match terminal_card_session_id(card) {
        Some(id) => crate::features::inspector::terminal::view(ctx, id),
        None => loading(
            ctx,
            "action-panel-loading",
            &format!("Connecting to {}…", machine_label(card)),
        ),
    };
    let mut column = Element::column(Role::Region)
        .with_test_id("action-panel")
        .with_label(format!("Terminal: {}", title(card)))
        .with_style(LayoutStyle::column().min_w(0.0).min_h(0.0).clip())
        .child(tab_bar(ctx, deck, card))
        .child(divider(ctx.tokens))
        .child(status_line(ctx, card))
        .child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .grow(1.0)
                        .shrink(1.0)
                        .min_h(0.0)
                        .align(Align::Stretch)
                        .clip(),
                )
                .with_background(ctx.tokens.bg_sidebar)
                .child(screen),
        );
    if let Some(controls) = controls(ctx, card) {
        column = column.child(divider(ctx.tokens)).child(controls);
    }
    column
}

pub(super) fn beside_action_panel(
    ctx: &RenderCtx<'_>,
    card: Element,
    deck: &DeckCard,
    shown: &TerminalCard,
    fit: &SideChatFit,
) -> Element {
    beside(ctx, card, 0, "card-split-main", "Card", panel(ctx, deck, shown), fit)
}
