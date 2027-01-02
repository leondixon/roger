use super::action_panel::beside_action_panel;
use super::approval::build_approval_card;
use super::ask::under_parent;
use super::blocked::build_blocked_card;
use super::card_header::{card_header, CardHeader};
use super::decision::build_decision_card;
use super::failed::build_failed_card;
use super::head::{
    head_text_style, measure_head_text, HeadItem,
};
use super::hold::hold_bar;
use super::mcp::build_mcp_setup_card;
use super::note::make_card_text_selectable;
use super::permission::build_permission_card;
use super::plan::build_plan_card;
use super::plan_side_chats::{shown_side_chat, side_chat_content_width, STACK_BELOW};
use super::reply::build_reply_card;
use super::results::build_results_card;
use super::review::build_review_card;
use super::strip::{card_names, CardNames};
use super::terminal::build_terminal_card;
use super::thread::build_thread_card;
use super::unblocked::unblocked_strip;
use super::vault::build_vault_card;
use super::worker_pair::build_worker_pair_card;
use super::machine_run::build_machine_run_card;
use super::workspace_repo::build_workspace_repo_card;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CanvasMode, CanvasStyle, ChatPane, Color, CursorKind, Ease, Edges, FontKind,
    CompactTab, FontWeight, IconKind, ResolvedTokens, Role, ScrollAxis, Shadow, ShellAction,
    TextAlign, TextStyle, ThreadsDockView, UiAction,
};
use roger_kit::{
    label, scroll_area, scroll_axis, scroll_into_view,
    steady_scrollbar,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{OrchDecision, OrchPlanSideChat, OrchTask};
use roger_state::logic::threads::threads_hud::compute_threads_dock_layout;
use roger_state::{DeckCard, DeckCardKind, PlanStage};

pub(crate) fn build_card_deck_stage(ctx: &RenderCtx<'_>) -> Element {
    let cards = ctx.deck_cards();
    let active_idx = if cards.is_empty() {
        0
    } else {
        ctx.state.selected_deck_index.min(cards.len() - 1)
    };
    let active_card = cards.get(active_idx);
    let (wide, compare_wide) = active_card.map_or((false, false), |card| card_widths(ctx, card));
    let fit = active_card
        .and_then(|card| plan_side_chat(ctx, card))
        .map(|chat| side_chat_content_width(ctx, chat))
        .or_else(|| {
            let panel = active_card.and_then(|card| ctx.state.action_panel(card));
            panel.map(|_| 0.0)
        })
        .map(|need| side_chat_fit(ctx, need));
    let (left_inset, right_inset, canvas_w) = fit
        .as_ref()
        .map_or_else(|| deck_insets(ctx, compare_wide), |fit| fit.insets);
    let target_width = fit
        .as_ref()
        .map_or_else(|| deck_max_width(ctx, wide, compare_wide), |fit| fit.card_w);
    let animated_width = ctx.ui.motion.value("deck-shell-width", target_width);
    let mut deck_shell_style = LayoutStyle::column()
        .w_full()
        .max_w(animated_width)
        .gap(10.0)
        .min_h(0.0)
        .shrink(0.0);
    deck_shell_style.max_height = Dim::Percent(100.0);

    let closable = ctx.state.opened_card_shown();
    let mut deck_shell = Element::column(Role::Region)
        .with_style(deck_shell_style)
        .with_motion(
            "deck-shell-width",
            target_width,
            target_width,
            180,
            Ease::Out,
        );
    if let Some(card) = active_card {
        let mut built = build_deck_card(ctx, card, active_idx, cards.len());
        crate::features::status_chips::chip_references(ctx, &card.task_id, &mut built, false);
        make_card_text_selectable(&mut built, &format!("card-text:{}", card.id));
        deck_shell = deck_shell
            .child(build_deck_nav(ctx, cards, active_idx))
            .child(built);
    }

    let anim_left = ctx.ui.motion.value("deck-stage-pad-left", left_inset);
    let anim_right = ctx.ui.motion.value("deck-stage-pad-right", right_inset);
    let padding = if ctx.is_compact() {
        Edges::new(6.0, anim_right, COMPACT_BOTTOM_GAP, anim_left)
    } else if deck_is_over_orbit(ctx) {
        let lift = if compute_threads_dock_layout(canvas_w).lift_pill_above_launcher {
            40.0
        } else {
            0.0
        };
        Edges::new(18.0, anim_right, 20.0 + lift, anim_left)
    } else {
        // why: the original pads the bottom by the left inset here, which sets the card's height.
        Edges::new(18.0, anim_right, anim_left, anim_right)
    };
    let launcher_extra_h = if ctx.is_compact() {
        0.0
    } else {
        crate::features::composer::launcher::launcher_layout(ctx).extra_height
    };
    let top_spacer = Element::container(Role::Region).with_style(
        LayoutStyle::default()
            .h(launcher_extra_h)
            .min_h(0.0)
            .grow(if ctx.is_compact() { 0.0 } else { 1.0 })
            .shrink(1.0),
    );
    let bottom_spacer = Element::container(Role::Region).with_style(
        LayoutStyle::default()
            .h(0.0)
            .min_h(0.0)
            .grow(1.0)
            .shrink(0.0),
    );
    let mut stage = Element::column(Role::Region);
    if closable {
        // why: only identified elements take clicks, so the gap beside the card stays inside it.
        deck_shell = deck_shell.with_test_id("deck-shell");
        stage = stage.with_test_id("deck-backdrop");
        stage.action = Some(UiAction::CloseThreadCard);
    }
    stage
        .with_style(
            LayoutStyle::column()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .padding(padding)
                .align(Align::Center)
                .justify(Justify::Start)
                .clip(),
        )
        .with_motion(
            "deck-stage-pad-left",
            left_inset,
            left_inset,
            180,
            Ease::Out,
        )
        .with_motion(
            "deck-stage-pad-right",
            right_inset,
            right_inset,
            180,
            Ease::Out,
        )
        .child(top_spacer)
        .child(deck_shell)
        .child(bottom_spacer)
}

pub(crate) fn active_card_max_width(ctx: &RenderCtx<'_>) -> f32 {
    let cards = ctx.deck_cards();
    let active_card = (ctx.state.canvas_mode == CanvasMode::Cards && !cards.is_empty())
        .then(|| &cards[ctx.state.selected_deck_index.min(cards.len() - 1)]);
    let (wide, compare_wide) = active_card.map_or((false, false), |card| card_widths(ctx, card));
    let (left_inset, right_inset, canvas_w) = deck_insets(ctx, compare_wide);
    let max_w = deck_max_width(ctx, wide, compare_wide);
    (canvas_w - left_inset - right_inset).max(280.0).min(max_w)
}

const SIDE_PLAN_MIN: f32 = 480.0;
const SIDE_CHAT_MIN: f32 = 350.0;
const SIDE_CHAT_RESTING_MAX: f32 = 450.0;

pub(super) struct SideChatFit {
    pub card_w: f32,
    pub side_w: f32,
    pub stacked: bool,
    insets: (f32, f32, f32),
}

pub(super) fn side_chat_fit(ctx: &RenderCtx<'_>, need: f32) -> SideChatFit {
    let cap = deck_max_width(ctx, false, true);
    let resting_insets = deck_insets(ctx, true);
    let room = |(left, right, canvas_w): (f32, f32, f32)| (canvas_w - left - right).max(280.0);
    let resting_card = room(resting_insets).min(cap);
    let stacked = resting_card <= STACK_BELOW;
    let resting_side = if stacked {
        resting_card
    } else {
        (resting_card * 0.38).clamp(SIDE_CHAT_MIN, SIDE_CHAT_RESTING_MAX)
    };
    let (mut card_w, mut insets) = (resting_card, resting_insets);
    if need > resting_side {
        let wanted = resting_card + need - resting_side;
        let grown_insets = insets_around(ctx, wanted);
        let grown = room(grown_insets).min(wanted);
        if grown > resting_card {
            (card_w, insets) = (grown, grown_insets);
        }
    }
    let side_w = if stacked {
        card_w
    } else {
        need.min(card_w - SIDE_PLAN_MIN - 1.0).max(resting_side)
    };
    SideChatFit {
        card_w,
        side_w,
        stacked,
        insets,
    }
}

pub(super) fn deck_insets(ctx: &RenderCtx<'_>, compare_wide: bool) -> (f32, f32, f32) {
    insets_around(ctx, if compare_wide { 1240.0 } else { 680.0 })
}

fn insets_around(ctx: &RenderCtx<'_>, card_max_w: f32) -> (f32, f32, f32) {
    if ctx.is_compact() {
        return (COMPACT_SIDE, COMPACT_SIDE, ctx.viewport.width);
    }
    let canvas_w = (ctx.viewport.width - 12.0).max(320.0);
    let dock_open = crate::features::dock::is_expanded(ctx);
    let elevated_dock = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let dock_w: f32 = if dock_open {
        if elevated_dock {
            308.0
        } else {
            264.0
        }
    } else {
        0.0
    };
    let slack_w = if crate::features::slack::is_inline_open(ctx) {
        roger_state::logic::threads::threads_hud::SLACK_PANEL_WIDTH
    } else {
        0.0
    };
    let right_dock_w = dock_w.max(slack_w);
    let left_dock_w = if crate::features::linear::pane_inline(ctx) {
        264.0
    } else {
        0.0
    };
    let dock_clearance = |w: f32| -> f32 {
        if w <= 0.0 {
            20.0
        } else {
            (w.ceil() + 32.0).max(20.0)
        }
    };
    let right_clear = dock_clearance(right_dock_w);
    let left_clear = dock_clearance(left_dock_w);
    let mirror = |side: f32, other: f32| -> f32 {
        side.max(other.min((canvas_w - card_max_w - other).floor()))
    };
    let right_inset = mirror(right_clear, left_clear);
    let left_inset = mirror(left_clear, right_inset);
    (left_inset, right_inset, canvas_w)
}

pub(super) fn deck_card_inner_width(ctx: &RenderCtx<'_>, wide: bool, compare_wide: bool) -> f32 {
    let (left_inset, right_inset, canvas_w) = deck_insets(ctx, compare_wide);
    let max_w = deck_max_width(ctx, wide, compare_wide);
    let card_w = (canvas_w - left_inset - right_inset).max(280.0).min(max_w);
    (card_w - 46.0).max(220.0)
}

pub(super) fn card_widths(ctx: &RenderCtx<'_>, card: &DeckCard) -> (bool, bool) {
    if card.kind == DeckCardKind::Chat {
        return (
            ctx.state.features.chats.chat_pane == ChatPane::Terminal,
            false,
        );
    }
    let Some(decision_id) = card.decision_id.as_deref() else {
        return (false, false);
    };
    match card.kind {
        DeckCardKind::Results => {
            let decision = ctx.state.decision_by_id(decision_id);
            let compared = decision.and_then(|decision| ctx.state.compared_results(decision));
            (true, compared.is_some())
        }
        DeckCardKind::Plan => {
            let artifact = ctx.state.plan_artifact(decision_id, &card.task_id);
            let content = artifact.and_then(|artifact| artifact.content.as_deref());
            let documented = content.is_some_and(|content| !content.trim().is_empty());
            let approving = ctx
                .state
                .decision_by_id(decision_id)
                .is_some_and(|d| ctx.state.plan_stage(d) == PlanStage::Approve);
            let reading = !approving && ctx.state.plan_reading(decision_id).comparing;
            (
                documented,
                plan_side_chat(ctx, card).is_some() || (documented && reading),
            )
        }
        _ => (false, false),
    }
}

pub(super) fn deck_max_width(ctx: &RenderCtx<'_>, wide: bool, compare_wide: bool) -> f32 {
    if ctx.is_compact() {
        return ctx.viewport.width - 2.0 * COMPACT_SIDE;
    }
    if compare_wide {
        (ctx.viewport.width * 0.95).min(1240.0)
    } else if wide {
        (ctx.viewport.width * 0.94).min(920.0)
    } else {
        820.0
    }
}

pub(super) fn plan_side_chat<'a>(
    ctx: &'a RenderCtx<'a>,
    card: &DeckCard,
) -> Option<&'a OrchPlanSideChat> {
    if card.kind != DeckCardKind::Plan {
        return None;
    }
    shown_side_chat(ctx, card.decision_id.as_deref()?)
}

fn build_deck_tab_pill(
    ctx: &RenderCtx<'_>,
    idx: usize,
    card: &DeckCard,
    selected: bool,
) -> Element {
    let test_id = &format!("deck-tab-{idx}");
    let CardNames {
        tab: text,
        name,
        tooltip,
        ..
    } = card_names(ctx.state, card);
    let spinning = card.kind == DeckCardKind::Chat && ctx.state.has_streaming_standalone_chat();
    let close = card.kind.closable().then(|| TabClose {
        test_id: format!("deck-tab-close-{idx}"),
        label: format!("Close {name}"),
        action: UiAction::DismissDeckCard(card.id.clone()),
    });
    let tokens = ctx.tokens;
    let close_hovered = close
        .as_ref()
        .is_some_and(|close| ctx.is_hovered(&close.test_id));
    let hovered = close_hovered || ctx.is_hovered(test_id);
    let (bg, border_color, fg) = if selected {
        (tokens.bg_surface, tokens.border_subtle, tokens.text_strong)
    } else if hovered {
        (
            tokens.bg_surface_hover,
            Color::TRANSPARENT,
            tokens.text_primary,
        )
    } else {
        (Color::TRANSPARENT, Color::TRANSPARENT, tokens.text_muted)
    };

    let dot_color = card_dot_color(card.kind, tokens);
    let lead = if spinning {
        Element::icon(IconKind::Loader2, dot_color, 9.0)
    } else {
        dot_el(dot_color, 6.0)
    };

    let mut el = Element::row(Role::Tab)
        .with_test_id(test_id)
        .with_label(name)
        .with_tooltip(tooltip)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .padding(Edges::new(
                    0.0,
                    if close.is_some() { 3.0 } else { 8.0 },
                    0.0,
                    8.0,
                ))
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_border(Border::new(1.0, border_color))
        .with_radius(6.0)
        .with_action(UiAction::SelectDeckIndex(idx))
        .with_focusable(true)
        .with_selected(selected)
        .with_cursor(CursorKind::Pointer)
        .child(lead)
        .child(label(text, 11.0, FontWeight::Medium, fg));

    if let Some(close) = close {
        el = el.child(deck_tab_close_slot(ctx, close, hovered, selected));
    }
    if bg.a > 0.0 {
        el = el.with_background(bg);
    }
    el
}

struct TabClose {
    test_id: String,
    label: String,
    action: UiAction,
}

fn deck_tab_close_slot(
    ctx: &RenderCtx<'_>,
    close: TabClose,
    shown: bool,
    selected: bool,
) -> Element {
    let tokens = ctx.tokens;
    let slot = LayoutStyle::row()
        .w(16.0)
        .h(16.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .shrink(0.0);
    if !shown {
        return Element::row(Role::Region).with_style(slot);
    }
    let hovered = ctx.is_hovered(&close.test_id);
    let mut el = Element::row(Role::Button)
        .with_test_id(&close.test_id)
        .with_label(close.label)
        .with_style(slot)
        .with_radius(4.0)
        .with_action(close.action)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip("Close card")
        .child(Element::icon(
            IconKind::X,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
            11.0,
        ));
    if hovered {
        el = el.with_background(if selected {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        });
    }
    el
}

fn deck_is_over_orbit(ctx: &RenderCtx<'_>) -> bool {
    matches!(
        ctx.state.canvas_style,
        CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
    )
}

const SCROLLBAR_LANE: f32 = 8.0;
const COMPACT_SIDE: f32 = 6.0;
const COMPACT_BOTTOM_GAP: f32 = 8.0;

fn compact_deck_nav(ctx: &RenderCtx<'_>, cards: &[DeckCard], active_idx: usize) -> Element {
    let tokens = ctx.tokens;
    let mut header = Element::row(Role::Region)
        .with_test_id("deck-header")
        .with_label("Deck header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(44.0)
                .align(Align::Center)
                .gap(2.0)
                .shrink(0.0),
        )
        .child(deck_arrow_button(
            "deck-prev",
            "Previous card",
            IconKind::ChevronLeft,
            UiAction::PrevDeckCard,
            active_idx == 0,
            ctx,
        ))
        .child(label(
            format!("{} of {}", active_idx + 1, cards.len()),
            12.0,
            FontWeight::Medium,
            tokens.text_muted,
        ))
        .child(deck_arrow_button(
            "deck-next",
            "Next card",
            IconKind::ChevronRight,
            UiAction::NextDeckCard,
            active_idx + 1 >= cards.len(),
            ctx,
        ))
        .child(roger_kit::spacer());
    if let Some(card) = cards.get(active_idx).filter(|card| card.kind.closable()) {
        let (name, action) = match card.kind {
            DeckCardKind::Plan | DeckCardKind::Decision => (
                "Back to threads",
                ShellAction::SetCompactTab(CompactTab::Threads).into(),
            ),
            _ => ("Close card", UiAction::DismissDeckCard(card.id.clone())),
        };
        header = header.child(deck_arrow_button(
            &format!("deck-tab-close-{active_idx}"),
            name,
            IconKind::X,
            action,
            false,
            ctx,
        ));
    }
    header
}

fn build_deck_nav(ctx: &RenderCtx<'_>, cards: &[DeckCard], active_idx: usize) -> Element {
    if ctx.is_compact() {
        return compact_deck_nav(ctx, cards, active_idx);
    }
    let tokens = ctx.tokens;
    let pills_scroll = scroll_area(ctx.ui, "deck-pills", tokens);
    let mut pills = scroll_axis(pills_scroll, ScrollAxis::Horizontal);
    if !cards.is_empty() {
        pills = scroll_into_view(pills, format!("deck-tab-{active_idx}"));
    }
    let mut pills = pills
        .with_role(Role::TabList)
        .with_label("Pending cards")
        .arrow_navigation(true)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .align(Align::Center)
                .padding(Edges::new(0.0, 0.0, SCROLLBAR_LANE, 0.0))
                .margin(Edges::new(0.0, 0.0, -SCROLLBAR_LANE, 0.0))
                .clip(),
        );
    pills = steady_scrollbar(pills, ctx.ui, tokens);

    for (idx, card) in cards.iter().enumerate() {
        pills = pills.child(build_deck_tab_pill(ctx, idx, card, idx == active_idx));
    }

    let orbit_backdrop = deck_is_over_orbit(ctx);
    let mut header = Element::row(Role::Region)
        .with_test_id("deck-header")
        .with_label("Deck header")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(2.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .gap(10.0)
                .shrink(0.0),
        )
        .child(pills);
    if orbit_backdrop {
        let wash = tokens.bg_chat.with_alpha(0.86);
        header = header
            .with_background(wash)
            .with_radius(tokens.radius_md)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 0.0,
                spread: 4.0,
                color: wash,
            });
    }

    if !cards.is_empty() {
        let counter = format!("{} of {}", active_idx + 1, cards.len());
        let counter_el = Element::text(
            counter,
            TextStyle {
                font: FontKind::Mono,
                size: 11.0,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Right,
                wrap: false,
            },
        )
        .with_style(
            LayoutStyle::default()
                .margin(Edges::new(0.0, 4.0, 0.0, 0.0))
                .shrink(0.0),
        );

        let mut arrows = Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).gap(4.0).shrink(0.0))
            .child(counter_el)
            .child(
                deck_arrow_button(
                    "deck-prev",
                    "Previous card",
                    IconKind::ChevronLeft,
                    UiAction::PrevDeckCard,
                    active_idx == 0,
                    ctx,
                )
                .with_tooltip("Previous card (←)"),
            )
            .child(
                deck_arrow_button(
                    "deck-next",
                    "Next card",
                    IconKind::ChevronRight,
                    UiAction::NextDeckCard,
                    active_idx + 1 >= cards.len(),
                    ctx,
                )
                .with_tooltip("Next card (→)"),
            );
        if orbit_backdrop {
            arrows = arrows.child(
                deck_arrow_button(
                    "deck-put-away",
                    "Put cards away",
                    IconKind::X,
                    UiAction::SetCanvasMode(CanvasMode::Orbit25),
                    false,
                    ctx,
                )
                .with_tooltip("Put cards away (Esc)"),
            );
        }
        header = header.child(arrows);
    }

    header
}

fn deck_arrow_button(
    test_id: &str,
    accessible_label: &str,
    icon: IconKind,
    action: UiAction,
    disabled: bool,
    ctx: &RenderCtx<'_>,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = !disabled && ctx.is_hovered(test_id);
    let button_size = if ctx.is_compact() { 44.0 } else { 24.0 };
    let mut el = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(accessible_label)
        .with_style(
            LayoutStyle::row()
                .w(button_size)
                .h(button_size)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(6.0)
        .with_focusable(true)
        .with_disabled(disabled)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .child(Element::icon(
            icon,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
            13.0,
        ));

    if !disabled {
        el = el.with_action(action);
    }
    if disabled {
        el = el.with_effects(0.35, 0.0, 0.0);
    } else if hovered {
        el = el
            .with_background(tokens.bg_surface_hover)
            .with_border(Border::new(1.0, tokens.border_subtle));
    }
    el
}

fn build_deck_card(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let shadow = Shadow {
        offset_x: 0.0,
        offset_y: 2.0,
        blur: 14.0,
        spread: 0.0,
        color: tokens.shadow_pop,
    };

    let base = Element::column(Role::Region)
        .selection_region(crate::features::chats::card_passage_region(&card.id))
        .with_test_id("active-deck-card")
        .guard_presses(card.id.clone())
        .with_label(card.title.clone())
        .with_style(LayoutStyle::column().w_full().shrink(1.0).min_h(0.0).clip())
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_lg)
        .with_shadow(shadow);

    let mut shown = match card.kind {
        DeckCardKind::Chat => crate::features::chats::standalone_card(ctx, base),
        DeckCardKind::Results => build_results_card(ctx, base, card, active_idx, total),
        DeckCardKind::MachineRun => build_machine_run_card(ctx, base, card, active_idx, total),
        DeckCardKind::Reply => build_reply_card(ctx, base, card, active_idx, total),
        DeckCardKind::McpSetup => build_mcp_setup_card(ctx, base, card, active_idx, total),
        DeckCardKind::WorkerPair => build_worker_pair_card(ctx, base, card, active_idx, total),
        DeckCardKind::WorkspaceRepo => {
            build_workspace_repo_card(ctx, base, card, active_idx, total)
        }
        DeckCardKind::Terminal => build_terminal_card(ctx, base, card, active_idx, total),
        DeckCardKind::VaultSecret => build_vault_card(ctx, base, card, active_idx, total),
        DeckCardKind::Plan => build_plan_card(ctx, base, card, active_idx, total),
        DeckCardKind::Decision => build_decision_card(ctx, base, card, active_idx, total),
        DeckCardKind::Permission => build_permission_card(ctx, base, card, active_idx, total),
        DeckCardKind::Approval => build_approval_card(ctx, base, card, active_idx, total),
        DeckCardKind::Review | DeckCardKind::Audit => {
            build_review_card(ctx, base, card, active_idx, total)
        }
        DeckCardKind::Failed => build_failed_card(ctx, base, card, active_idx, total),
        DeckCardKind::Blocked => build_blocked_card(ctx, base, card, active_idx, total),
        DeckCardKind::Thread => build_thread_card(ctx, base, card, active_idx, total),
    };
    if let Some(strip) = unblocked_strip(ctx, card) {
        shown.children.insert(1, strip);
    }
    if let Some(bar) = hold_bar(ctx, card) {
        shown
            .children
            .insert(shown.children.len().saturating_sub(1), bar);
    }
    let shown = under_parent(ctx, card, shown);
    match ctx.state.action_panel(card) {
        Some(terminal) if plan_side_chat(ctx, card).is_none() => {
            beside_action_panel(ctx, shown, card, terminal, &side_chat_fit(ctx, 0.0))
        }
        _ => shown,
    }
}

pub(super) fn build_card_head(
    ctx: &RenderCtx<'_>,
    card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let decision = card
        .decision_id
        .as_deref()
        .and_then(|id| ctx.state.decision_by_id(id));
    let task = ctx.state.task_by_id(&card.task_id);
    let safeguard_blocked = card.kind == DeckCardKind::Decision
        && (decision.is_some_and(OrchDecision::is_safeguard_block)
            || task.is_some_and(OrchTask::is_safeguard_blocked));
    let status_label = if safeguard_blocked {
        "Blocked by safeguards"
    } else {
        card.kind.label()
    };
    let mut header = CardHeader::new(
        ctx,
        card,
        status_label,
        card_dot_color(card.kind, tokens),
        (active_idx, total),
    )
    .with_catch_up(ctx);
    if safeguard_blocked {
        header.icon = Some(Element::icon(IconKind::ShieldAlert, tokens.warning, 12.0));
    }

    let plan = card
        .decision_id
        .as_deref()
        .filter(|_| card.kind == DeckCardKind::Plan)
        .and_then(|id| ctx.state.decision_by_id(id));
    if let Some(artifact) = plan
        .and_then(|plan| ctx.state.plan_artifact(&plan.id, &card.task_id))
        .filter(|artifact| artifact.version >= 2)
    {
        let suffix = if artifact.edited_by_user {
            " · You"
        } else {
            ""
        };
        let text = format!("v{}{suffix}", artifact.version);
        let width = measure_head_text(&text, FontKind::Mono.normal(), 11.0, FontWeight::SemiBold);
        header.extras.push(HeadItem::new(
            Element::text(
                text,
                head_text_style(FontKind::Mono, FontWeight::SemiBold, tokens.accent_text),
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
            width,
        ));
    }
    if plan.is_some_and(|plan| {
        ctx.state.plan_has_stepper(plan) && ctx.state.plan_stage(plan) == PlanStage::Approve
    }) {
        if let Some((_, color)) = header.position.as_mut() {
            *color = tokens.success;
        }
    }
    card_header(ctx, header)
}

pub(super) fn card_relations(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<Element> {
    let task = ctx.state.task_by_id(&card.task_id)?;
    crate::features::status_chips::relations_strip(ctx, task, false)
}

fn dot_el(color: Color, size: f32) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .with_background(color)
        .with_radius(size * 0.5)
}

pub(super) fn card_dot_color(kind: DeckCardKind, tokens: &ResolvedTokens) -> Color {
    match kind {
        DeckCardKind::Plan => tokens.success,
        DeckCardKind::Decision => tokens.warning,
        DeckCardKind::Permission | DeckCardKind::Approval => tokens.danger,
        DeckCardKind::Review => tokens.accent_text,
        DeckCardKind::Audit => tokens.accent_text,
        DeckCardKind::Failed => tokens.danger,
        DeckCardKind::Blocked | DeckCardKind::Thread => tokens.text_muted,
        DeckCardKind::Results | DeckCardKind::Chat => tokens.accent_text,
        DeckCardKind::Reply => tokens.warning,
        DeckCardKind::McpSetup
        | DeckCardKind::WorkerPair
        | DeckCardKind::WorkspaceRepo
        | DeckCardKind::MachineRun
        | DeckCardKind::Terminal
        | DeckCardKind::VaultSecret => tokens.accent_text,
    }
}
