mod dialogs;
mod rows;
mod status;

pub use status::readout;

use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, ComposerAction, CursorKind, DockAction, FontWeight, IconKind, ResolvedTokens,
    Role, Shadow, ThreadsDockView, UiAction,
};
use roger_kit::{divider, label, scroll_area, spacer};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{ChatCommand, OrchTaskStatus};
use roger_state::features::dock::DockThreads;
use roger_state::logic::threads::assignments::TicketPrefixes;
use roger_state::logic::threads::threads_hud::{
    compute_slack_panel_layout, compute_threads_dock_layout, compute_threads_dock_max_height,
    SlackDockState, ThreadDockSection, SLACK_PANEL_GAP, SLACK_PANEL_TOP, SLACK_PANEL_WIDTH,
    SLACK_PILL_HEIGHT,
};

// why: the viewport includes the titlebar above the canvas the dock is placed in.
const TITLEBAR: f32 = 44.0;
const EDGE: f32 = 16.0;
const ABOVE_LAUNCHER: f32 = 112.0;

struct Dock<'a, 's> {
    ctx: &'a RenderCtx<'s>,
    threads: DockThreads<'a>,
    prefixes: TicketPrefixes,
    width: f32,
}

impl Dock<'_, '_> {
    fn short(&self, text: &str, reserved: f32, size: f32) -> String {
        let fits = ((self.width - reserved) / (size * 0.5)).max(8.0) as usize;
        if text.chars().count() <= fits {
            return text.to_string();
        }
        let kept: String = text.chars().take(fits.saturating_sub(1)).collect();
        format!("{}…", kept.trim_end())
    }
}

fn small_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    icon: IconKind,
    action: UiAction,
) -> Element {
    crate::features::composer::icon_button(ctx, id, name, icon, 20.0, action)
}

fn link_button(ctx: &RenderCtx<'_>, id: &str, text: String, action: UiAction) -> Element {
    let tokens = ctx.tokens;
    let ink = if ctx.is_hovered(id) || ctx.is_focused(id) {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text.clone())
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(6.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .child(label(text, 10.5, FontWeight::Medium, ink))
}

fn shadow() -> Shadow {
    Shadow {
        offset_x: 0.0,
        offset_y: 8.0,
        blur: 24.0,
        spread: 0.0,
        color: Color::rgba(0.0, 0.0, 0.0, 0.36),
    }
}

fn heading(ctx: &RenderCtx<'_>, title: &str, count: usize, note: Option<&str>) -> Element {
    let tokens = ctx.tokens;
    let mut row = Element::row(Role::Heading)
        .with_label(title)
        .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(1.0))
        .child(label(title, 12.0, FontWeight::Medium, tokens.text_primary))
        .child(label(
            count.to_string(),
            10.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    if let Some(note) = note {
        row = row.child(label(note, 10.0, FontWeight::Regular, tokens.text_muted));
    }
    row
}

fn queued_filter(dock: &Dock<'_, '_>) -> Element {
    let queued = dock.threads.selection.visible.queued.len();
    let only = dock.ctx.state.features.dock.queued_only;
    let tab = |id: &str, text: String, on: bool, value: bool| {
        link_button(dock.ctx, id, text, DockAction::ShowQueuedOnly(value).into())
            .with_selected(on)
            .with_background(if on {
                dock.ctx.tokens.bg_selected
            } else {
                Color::TRANSPARENT
            })
    };
    Element::row(Role::TabList)
        .with_label("Filter threads")
        .with_style(LayoutStyle::row().gap(2.0))
        .child(tab("dock-filter-all", "All".to_string(), !only, false))
        .child(tab(
            "dock-filter-queued",
            format!("Queued ({queued})"),
            only,
            true,
        ))
}

fn queued_filter_applies(ctx: &RenderCtx<'_>) -> bool {
    ctx.state.perf_display_style == roger_core::PerfDisplayStyle::Compact
        && ctx.state.threads_dock_view == ThreadsDockView::Recent
}

fn header(dock: &Dock<'_, '_>) -> Element {
    let ctx = dock.ctx;
    let selection = &dock.threads.selection;
    let title = match ctx.state.threads_dock_view {
        ThreadsDockView::Failed => heading(
            ctx,
            "Failed / Cancelled",
            dock.threads.recent_ended.len(),
            Some("Last 7 days"),
        ),
        ThreadsDockView::History => heading(
            ctx,
            "Thread history",
            selection.all.attention.len()
                + selection.all.working.len()
                + selection.all.queued.len()
                + selection.all.blocked.len()
                + selection.all.paused.len()
                + selection.all.completed.len()
                + selection.all.ended.len(),
            None,
        ),
        ThreadsDockView::Recent => heading(ctx, "Threads", selection.visible_count, None),
    };
    let mut row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(4.0)
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(title)
        .child(spacer());
    if queued_filter_applies(ctx) {
        row = row.child(queued_filter(dock));
    }
    let resetting = ctx.state.is_loading(ChatCommand::ResetOrchestrator {});
    row.child(
        small_button(
            ctx,
            "dock-reset-btn",
            "Reset intake session",
            IconKind::RotateCcw,
            ComposerAction::NewSession.into(),
        )
        .with_disabled(resetting)
        .with_tooltip("Start fresh intake session"),
    )
    .child(
        small_button(
            ctx,
            "dock-collapse-btn",
            "Collapse threads dock",
            IconKind::ChevronDown,
            UiAction::ToggleThreadsDock,
        )
        .with_tooltip("Collapse threads (⌘\\)"),
    )
}

fn empty_line(ctx: &RenderCtx<'_>, text: &str) -> Element {
    Element::row(Role::Region)
        .with_label(text)
        .with_style(LayoutStyle::row().w_full().px(8.0).py(12.0))
        .child(roger_kit::paragraph(text, 11.0, ctx.tokens.text_muted, 1.4))
}

fn body(dock: &Dock<'_, '_>) -> Element {
    let ctx = dock.ctx;
    let list = scroll_area(ctx.ui, "threads-list", ctx.tokens)
        .with_role(Role::List)
        .with_label("Threads")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(6.0)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        );
    let selection = &dock.threads.selection;
    let view = ctx.state.threads_dock_view;
    if view == ThreadsDockView::Failed {
        if dock.threads.recent_ended.is_empty() {
            let text = if dock.threads.ended_in_window > 0 {
                "Nothing left to look at from the last 7 days."
            } else {
                "Nothing failed or cancelled in the last 7 days."
            };
            return list.child(empty_line(ctx, text));
        }
        return list.children(
            dock.threads
                .recent_ended
                .iter()
                .map(|task| rows::ended_row(dock, task)),
        );
    }
    if ctx.state.every_task().next().is_none() {
        return list.child(empty_line(
            ctx,
            "No threads yet. Use the bar below to start one.",
        ));
    }
    if view == ThreadsDockView::Recent && selection.visible_count == 0 {
        return list.child(empty_line(ctx, "All recent threads cleared."));
    }
    let queued_only = queued_filter_applies(ctx) && ctx.state.features.dock.queued_only;
    let groups = match view {
        ThreadsDockView::History => &selection.all,
        _ => &selection.visible,
    };
    if queued_only && groups.queued.is_empty() {
        return list.child(empty_line(ctx, "No queued threads."));
    }
    let steps = dock.threads.steps();
    let sections = roger_state::logic::threads::threads_hud::split_dock_sections(groups, &steps);
    list.children(
        sections
            .into_iter()
            .filter(|(section, tasks)| {
                !tasks.is_empty() && (!queued_only || *section == ThreadDockSection::Queued)
            })
            .map(|(section, tasks)| rows::section(dock, section, &tasks, queued_only)),
    )
}

fn footer(dock: &Dock<'_, '_>) -> Option<Element> {
    let ctx = dock.ctx;
    let view = ctx.state.threads_dock_view;
    let hidden = dock.threads.selection.hidden_history.len();
    let ended = &dock.threads.recent_ended;
    let closed_subthreads = dock.threads.subthreads.values().any(|subs| {
        subs.iter()
            .any(|task| !roger_state::logic::threads::subthreads::is_open_subthread(task))
    });
    if view == ThreadsDockView::Recent && hidden == 0 && ended.is_empty() && !closed_subthreads {
        return None;
    }
    let back = |count: usize| {
        let text = if count > 0 {
            format!("Back to recent ({count})")
        } else {
            "Back to recent".to_string()
        };
        link_button(
            ctx,
            "dock-view-recent",
            text,
            UiAction::SetThreadsDockView(ThreadsDockView::Recent),
        )
    };
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .align(Align::Center)
            .justify(Justify::SpaceBetween)
            .shrink(0.0),
    );
    if view == ThreadsDockView::Failed {
        return Some(row.child(back(0)));
    }
    if !ended.is_empty() {
        let mut failed = link_button(
            ctx,
            "dock-view-failed",
            format!("Failed / Cancelled ({})", ended.len()),
            UiAction::SetThreadsDockView(ThreadsDockView::Failed),
        );
        if ended
            .iter()
            .any(|task| task.status == OrchTaskStatus::Failed)
        {
            failed.children.insert(0, dot(ctx.tokens.danger));
        }
        row = row.child(failed);
    }
    row = row.child(spacer());
    if view == ThreadsDockView::History {
        row = row.child(back(hidden));
    } else if hidden > 0 || closed_subthreads {
        let text = if hidden > 0 {
            format!("History ({hidden})")
        } else {
            "History".to_string()
        };
        row = row.child(link_button(
            ctx,
            "dock-view-history",
            text,
            UiAction::SetThreadsDockView(ThreadsDockView::History),
        ));
    }
    Some(row)
}

fn dot(color: Color) -> Element {
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
        .with_background(color)
        .with_radius(3.0)
}

pub fn dock(ctx: &RenderCtx<'_>) -> Element {
    let tokens: &ResolvedTokens = ctx.tokens;
    let layout = compute_threads_dock_layout(ctx.viewport.width);
    let elevated = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let (width, lifted) = if elevated {
        (
            layout.expanded_dock_width,
            layout.lift_expanded_dock_above_launcher,
        )
    } else {
        (layout.dock_width, layout.lift_dock_above_launcher)
    };
    let bottom = if lifted { ABOVE_LAUNCHER } else { EDGE };
    let dock = Dock {
        ctx,
        threads: ctx.state.dock_threads(),
        prefixes: ctx.state.ticket_prefixes(),
        width,
    };
    let slack_open = crate::features::slack::is_open(ctx);
    let slack_state = match (slack_open, ctx.state.slack_configured()) {
        (true, _) => SlackDockState::Panel,
        (false, true) => SlackDockState::Pill,
        (false, false) => SlackDockState::None,
    };
    let canvas_height = ctx.viewport.height - TITLEBAR;
    let height = compute_threads_dock_max_height(canvas_height, lifted, slack_state);
    let mut card = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .w(width)
            .max_h(height)
            .gap(6.0)
            .shrink(1.0)
            .min_h(0.0)
            .p(if elevated { 10.0 } else { 0.0 }),
    );
    if elevated {
        card = card
            .with_test_id("threads-history-card")
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(12.0)
            .with_shadow(shadow());
    }
    card = card
        .children(status::usage(&dock))
        .child(status::compute(&dock))
        .child(divider(tokens))
        .child(header(&dock))
        .child(body(&dock))
        .children(footer(&dock));
    let sidebar = Element::column(Role::Region)
        .with_test_id("threads-sidebar")
        .with_label("Background threads");
    // why: an open Slack panel takes whatever height the dock leaves under the top bar.
    let inset = AbsoluteInset::new(
        slack_open.then_some(SLACK_PANEL_TOP),
        Some(EDGE),
        Some(bottom),
        None,
    );
    let outer = if slack_open {
        width.max(SLACK_PANEL_WIDTH)
    } else {
        width
    };
    sidebar
        .with_style(
            LayoutStyle::column()
                .pos_absolute(inset)
                .w(outer)
                .gap(if slack_open { SLACK_PANEL_GAP } else { 6.0 })
                .align(Align::End)
                .justify(Justify::End),
        )
        .children(crate::features::slack::section(ctx))
        .child(card)
        .children(dialogs::overlays(&dock))
}

fn launcher_clearance(ctx: &RenderCtx<'_>, bottom: f32) -> Element {
    let pill_top = bottom + SLACK_PILL_HEIGHT;
    let layout = compute_slack_panel_layout(
        ctx.viewport.width,
        ctx.viewport.height - TITLEBAR,
        pill_top,
        ABOVE_LAUNCHER - SLACK_PANEL_GAP,
    );
    let height = (layout.bottom - pill_top - SLACK_PANEL_GAP).max(0.0);
    Element::container(Role::Region).with_style(LayoutStyle::default().w(1.0).h(height).shrink(0.0))
}

pub fn collapsed(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let threads = ctx.state.dock_threads();
    let groups = &threads.selection.all;
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let cards = threads.cards.len();
    let merging = groups
        .working
        .iter()
        .chain(&groups.attention)
        .filter(|task| task.merge_queued || task.merge_in_progress)
        .count();
    let mut segments: Vec<(Color, String)> = [
        (tokens.warning, cards, count(cards, "card", "cards")),
        (
            tokens.success,
            groups.working.len(),
            format!("{} working", groups.working.len()),
        ),
        (
            tokens.text_muted,
            groups.queued.len(),
            format!("{} queued", groups.queued.len()),
        ),
        (
            tokens.text_muted,
            groups.blocked.len(),
            format!("{} blocked", groups.blocked.len()),
        ),
        (
            tokens.warning,
            groups.paused.len(),
            format!("{} paused", groups.paused.len()),
        ),
        (
            tokens.accent_text,
            merging,
            format!("{merging} merge queued"),
        ),
    ]
    .into_iter()
    .filter(|(_, n, _)| *n > 0)
    .map(|(color, _, text)| (color, text))
    .collect();
    if segments.is_empty() {
        let done = threads.selection.visible.completed.len();
        let hidden = threads.selection.hidden_history.len();
        segments.push(if done > 0 {
            (tokens.success, format!("{done} done"))
        } else if hidden > 0 {
            (tokens.text_muted, format!("History ({hidden})"))
        } else {
            (tokens.text_muted, "Threads".to_string())
        });
    }
    let summary = segments
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let hovered = ctx.is_hovered("dock-expand-btn");
    let mut pill = Element::row(Role::Button)
        .with_test_id("dock-expand-btn")
        .with_label(format!("Show background threads: {summary}"))
        .with_action(DockAction::Expand.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip("Show background threads (⌘\\)")
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(999.0)
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        })
        .with_border(Border::new(1.0, tokens.border_subtle));
    for (index, (color, text)) in segments.into_iter().enumerate() {
        if index > 0 {
            pill = pill.child(label("·", 11.0, FontWeight::Regular, tokens.text_muted));
        }
        pill = pill.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(5.0).align(Align::Center))
                .child(dot(color))
                .child(label(text, 11.0, FontWeight::Medium, tokens.text_secondary)),
        );
    }
    pill = pill.child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 11.0));
    let layout = compute_threads_dock_layout(ctx.viewport.width);
    let bottom = if layout.lift_pill_above_launcher {
        ABOVE_LAUNCHER
    } else {
        EDGE
    };
    let slack_open = crate::features::slack::is_open(ctx);
    let inset = AbsoluteInset::new(
        slack_open.then_some(SLACK_PANEL_TOP),
        Some(EDGE),
        Some(bottom),
        None,
    );
    Element::column(Role::Region)
        .with_test_id("threads-dock-collapsed")
        .with_label("Collapsed threads dock")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(inset)
                .justify(Justify::End)
                .align(Align::End)
                .gap(8.0),
        )
        .children(crate::features::slack::section(ctx))
        .children(slack_open.then(|| launcher_clearance(ctx, bottom)))
        .child(pill)
}
