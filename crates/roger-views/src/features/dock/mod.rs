mod dialogs;
mod rows;
mod status;

pub(crate) use dialogs::flag_dialog;
pub(crate) use rows::live_spinner;
pub use rows::{robot_face_for_task, robot_tick};
pub use status::readout;

use crate::features::shell::compact::{STRIP_HEIGHT, TAB_BAR_HEIGHT, TAP};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, ComposerAction, CursorKind, DockAction, Ease, Edges, FontWeight, IconKind,
    PaintCommand, Point, ResolvedTokens, Role, Shadow, ShellAction, Stroke, ThemeMode,
    ThreadsDockView, UiAction, VectorPath, Wave,
};
use roger_kit::{
    divider, label, pull_to_refresh, quiet_scroll_area, quiet_virtual_list, wrapping_row,
    PULL_THRESHOLD,
};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{ChatCommand, OrchTaskStatus};
use roger_state::features::dock::DockThreads;
use roger_state::logic::threads::assignments::TicketPrefixes;
use roger_state::logic::threads::crew::CrewIdentities;
use roger_state::logic::threads::threads_hud::{
    compute_slack_panel_layout, compute_threads_dock_layout, compute_threads_dock_max_height,
    SlackDockState, ThreadDockSection, SLACK_PANEL_GAP, SLACK_PANEL_TOP, SLACK_PANEL_WIDTH,
    SLACK_PILL_HEIGHT,
};

const TITLEBAR: f32 = 44.0;
const EDGE: f32 = 16.0;
const ABOVE_LAUNCHER: f32 = 88.0;
const COMPACT_BOTTOM: f32 = 8.0;
const PULL_ROW_MAX: f32 = 72.0;

pub(crate) fn is_expanded(ctx: &RenderCtx<'_>) -> bool {
    let has_recent = match ctx.precomputed_dock {
        Some(threads) => threads.selection.visible_count > 0,
        None => ctx.state.dock_threads().selection.visible_count > 0,
    };
    let expanded = if crate::features::orbit::is_quiet_light(ctx) {
        !ctx.state.threads_dock_expanded || ctx.state.threads_dock_view != ThreadsDockView::Recent
    } else {
        ctx.state.threads_dock_expanded
    };
    expanded && (has_recent || ctx.state.threads_dock_view != ThreadsDockView::Recent)
}

struct Dock<'a, 's> {
    ctx: &'a RenderCtx<'s>,
    threads: &'a DockThreads<'s>,
    crew: CrewIdentities,
    prefixes: TicketPrefixes,
    width: f32,
    elevated: bool,
    active: bool,
}

pub(super) fn sidebar_row_hover(tokens: &ResolvedTokens) -> Color {
    match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.045),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.045),
    }
}

pub(crate) fn diagonal_hatch(width: f32, height: f32, color: Color) -> Element {
    let step = 8.0 * std::f32::consts::SQRT_2;
    let span = height + 8.0;
    let mut commands = Vec::new();
    let mut x = -span;
    while x < width + 8.0 {
        let path = VectorPath::default()
            .move_to(Point::new(x, height + 4.0))
            .line_to(Point::new(x + span, -4.0));
        commands.push(PaintCommand::Path {
            path: path.into(),
            fill: None,
            stroke: Some(Stroke::new(4.0, color)),
        });
        x += step;
    }
    Element::container(Role::Region)
        .with_style(
            LayoutStyle::default()
                .pos_absolute(AbsoluteInset::new(
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                    Some(1.0),
                ))
                .clip(),
        )
        .with_radius(5.0)
        .child(
            Element::drawing(commands)
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
        )
}

fn is_dock_id(id: &str) -> bool {
    id.starts_with("dock-")
        || id.starts_with("task-")
        || id.starts_with("blocked-")
        || id.starts_with("threads-")
}

fn small_button(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    icon: IconKind,
    icon_size: f32,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(id) || ctx.is_focused(id);
    let color = if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(name)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .child(Element::icon(icon, color, icon_size));
    if hovered {
        btn = btn.with_background(tokens.bg_surface_hover);
    }
    btn
}

fn link_button(ctx: &RenderCtx<'_>, id: &str, text: String, action: UiAction) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(id) || ctx.is_focused(id);
    let ink = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted.with_alpha(0.8)
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text.clone())
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(6.0, 2.0))
                .gap(5.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .child(label(text, 10.0, FontWeight::Medium, ink).ellipsis());
    if hovered {
        btn = btn.with_background(sidebar_row_hover(tokens));
    }
    btn
}

fn shadow(tokens: &ResolvedTokens) -> Shadow {
    Shadow {
        offset_x: 0.0,
        offset_y: 10.0,
        blur: 28.0,
        spread: 0.0,
        color: tokens.shadow_pop,
    }
}

fn heading(
    ctx: &RenderCtx<'_>,
    title: &str,
    count: usize,
    note: Option<&str>,
    active: bool,
) -> Element {
    let tokens = ctx.tokens;
    let title_ink = if active {
        tokens.text_secondary
    } else {
        tokens.text_muted
    };
    let mut row = Element::row(Role::Heading)
        .with_label(title)
        .with_style(
            LayoutStyle::row()
                .gap(5.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(1.0),
        )
        .child(
            Element::text(
                title,
                roger_core::TextStyle {
                    font: roger_core::FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.45,
                    color: title_ink,
                    align: roger_core::TextAlign::Left,
                    wrap: false,
                },
            )
            .with_letter_spacing_em(0.01)
            .ellipsis(),
        )
        .child(
            Element::text(
                count.to_string(),
                roger_core::TextStyle {
                    font: roger_core::FontKind::Sans,
                    size: 10.0,
                    weight: FontWeight::Medium,
                    line_height: 1.45,
                    color: tokens.text_muted.with_alpha(0.68),
                    align: roger_core::TextAlign::Left,
                    wrap: false,
                },
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );
    if let Some(note) = note {
        row = row.child(
            Element::text(
                note,
                roger_core::TextStyle {
                    font: roger_core::FontKind::Sans,
                    size: 10.0,
                    weight: FontWeight::Regular,
                    line_height: 1.45,
                    color: tokens.text_muted.with_alpha(0.68),
                    align: roger_core::TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        );
    }
    row
}

fn queued_filter(dock: &Dock<'_, '_>) -> Element {
    let tokens = dock.ctx.tokens;
    let queued = dock.threads.selection.visible.queued.len();
    let only = dock.ctx.state.features.dock.queued_only;
    let tab = |id: &str, text: String, on: bool, value: bool| {
        let hovered = dock.ctx.is_hovered(id) || dock.ctx.is_focused(id);
        let ink = if on {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(text.clone())
            .with_selected(on)
            .with_action(DockAction::ShowQueuedOnly(value).into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .h(18.0)
                    .px(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(999.0)
            .with_background(if on {
                tokens.bg_surface_active
            } else {
                Color::TRANSPARENT
            })
            .child(label(text, 9.5, FontWeight::Medium, ink))
    };
    Element::row(Role::TabList)
        .with_label("Filter threads")
        .with_style(
            LayoutStyle::row()
                .p(1.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.72))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(999.0)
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
            dock.active,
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
            dock.active,
        ),
        ThreadsDockView::Recent => {
            heading(ctx, "Threads", selection.visible_count, None, dock.active)
        }
    };
    if ctx.is_compact() {
        return compact_header(dock, title);
    }
    let pad = if dock.elevated {
        Edges::new(8.0, 8.0, 6.0, 11.0)
    } else {
        Edges::new(4.0, 4.0, 4.0, 7.0)
    };
    let row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(pad)
                .gap(6.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(title);
    let resetting = ctx.state.is_loading(ChatCommand::ResetOrchestrator {});
    let target_opacity = if dock.active { 1.0 } else { 0.0 };
    let actions_opacity = ctx.ui.motion.value("dock:head-actions", target_opacity);
    let actions = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(2.0).align(Align::Center).shrink(0.0))
        .with_motion(
            "dock:head-actions",
            target_opacity,
            target_opacity,
            100,
            Ease::Out,
        )
        .with_effects(actions_opacity, 0.0, 0.0)
        .child(
            small_button(
                ctx,
                "dock-reset-btn",
                "Reset intake session",
                IconKind::RotateCcw,
                11.0,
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
                13.0,
                UiAction::ToggleThreadsDock,
            )
            .with_tooltip("Collapse threads (⌘\\)"),
        );
    let mut right = wrapping_row(6.0);
    if queued_filter_applies(ctx) {
        right = right.child(queued_filter(dock));
    }
    row.child(right.child(actions))
}

fn compact_header(dock: &Dock<'_, '_>, title: Element) -> Element {
    let ctx = dock.ctx;
    let left = if dock.elevated { 11.0 } else { 7.0 };
    let status = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .clip(),
        )
        .children(crate::features::composer::launcher::echo(ctx));
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(TAP)
                .padding(Edges::new(0.0, 0.0, 0.0, left))
                .gap(6.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(title)
        .children(queued_filter_applies(ctx).then(|| queued_filter(dock)))
        .child(status)
        .child(refresh_button(ctx))
}

fn refresh_button(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let id = "dock-refresh-btn";
    let refreshing = ctx.state.is_refreshing();
    let mark = if refreshing {
        rows::live_spinner(ctx, 14.0, tokens.text_primary.with_alpha(0.75))
    } else {
        Element::icon(IconKind::Refresh, tokens.text_secondary, 16.0)
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(if refreshing {
            "Refreshing…"
        } else {
            "Refresh"
        })
        .with_action(ShellAction::Refresh.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w(TAP)
                .h(TAP)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .child(mark);
    if ctx.is_hovered(id) || ctx.is_focused(id) {
        btn = btn.with_background(tokens.bg_surface_hover);
    }
    btn
}

fn pull_row(ctx: &RenderCtx<'_>) -> Option<Element> {
    let distance = ctx.ui.pull_distance("threads-list");
    if distance <= 0.0 {
        return None;
    }
    let text = if distance >= PULL_THRESHOLD {
        "Release to refresh"
    } else {
        "Pull to refresh"
    };
    Some(
        Element::row(Role::Region)
            .with_test_id("dock-pull-indicator")
            .with_label(text)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(distance.min(PULL_ROW_MAX))
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0)
                    .clip(),
            )
            .child(label(
                text,
                11.0,
                FontWeight::Medium,
                ctx.tokens.text_muted,
            )),
    )
}

fn empty_line(ctx: &RenderCtx<'_>, text: &str) -> Element {
    Element::row(Role::Region)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(6.0, 10.0))
                .justify(Justify::Center),
        )
        .child(roger_kit::paragraph(text, 11.0, ctx.tokens.text_muted, 1.4))
}

fn body(dock: &Dock<'_, '_>) -> Element {
    let ctx = dock.ctx;
    let pad = if dock.elevated {
        Edges::new(4.0, 6.0, 6.0, 6.0)
    } else {
        Edges::new(2.0, 3.0, 4.0, 3.0)
    };
    let view = ctx.state.threads_dock_view;
    let fill = if ctx.is_compact() { 1.0 } else { 0.0 };
    let pulls = ctx.is_compact() && view == ThreadsDockView::Recent;
    let refreshes = |area: Element| {
        if pulls {
            pull_to_refresh(area, ShellAction::Refresh.into())
        } else {
            area
        }
    };
    let list = refreshes(quiet_scroll_area(ctx.ui, "threads-list", ctx.tokens))
        .with_role(Role::List)
        .with_label("Threads")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .gap(8.0)
                .padding(pad)
                .grow(fill)
                .shrink(1.0)
                .min_h(0.0)
                .clip(),
        );
    let selection = &dock.threads.selection;
    if view == ThreadsDockView::Failed {
        if dock.threads.recent_ended.is_empty() {
            let text = if dock.threads.ended_in_window > 0 {
                "Nothing left to look at from the last 7 days."
            } else {
                "Nothing failed or cancelled in the last 7 days."
            };
            return list.child(empty_line(ctx, text));
        }
        return list.child(
            Element::column(Role::Region)
                .with_label("Failed and cancelled threads")
                .with_style(LayoutStyle::column().w_full().gap(1.0).shrink(0.0))
                .children(
                    dock.threads
                        .recent_ended
                        .iter()
                        .map(|task| rows::ended_row(dock, task)),
                ),
        );
    }
    if ctx.state.every_task().next().is_none() {
        return list.child(empty_line(
            ctx,
            if ctx.is_compact() {
                "No threads yet. Tap + to start one."
            } else {
                "No threads yet. Use the bar below to start one."
            },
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
    let sections: Vec<(ThreadDockSection, Vec<&roger_protocol::OrchTask>)> =
        roger_state::logic::threads::threads_hud::split_dock_sections(groups, &steps)
            .into_iter()
            .filter(|(section, tasks)| {
                !tasks.is_empty() && (!queued_only || *section == ThreadDockSection::Queued)
            })
            .collect();

    let any_sliding = sections.iter().any(|(section, _)| {
        let key = roger_state::features::dock::section_key(*section);
        let collapsed = !queued_only && ctx.state.is_section_collapsed(key);
        let target = if collapsed { 0.0 } else { 1.0 };
        let open_t = ctx.ui.motion.value(&format!("dock-sec:{key}"), target);
        open_t > 0.01 && open_t < 0.999
    });
    if any_sliding {
        return list.children(
            sections
                .into_iter()
                .map(|(section, tasks)| rows::section(dock, section, &tasks, queued_only)),
        );
    }

    enum DockItem<'a> {
        Header {
            section: ThreadDockSection,
            count: usize,
            top_pad: f32,
            collapsed: bool,
        },
        Task {
            section: ThreadDockSection,
            task: &'a roger_protocol::OrchTask,
            top_pad: f32,
        },
    }

    let mut items: Vec<DockItem<'_>> = Vec::new();
    for (sec_idx, (section, tasks)) in sections.iter().enumerate() {
        let key = roger_state::features::dock::section_key(*section);
        let collapsed = !queued_only && ctx.state.is_section_collapsed(key);
        items.push(DockItem::Header {
            section: *section,
            count: tasks.len(),
            top_pad: if sec_idx == 0 { 0.0 } else { 8.0 },
            collapsed,
        });
        if !collapsed {
            for (row_idx, task) in tasks.iter().enumerate() {
                items.push(DockItem::Task {
                    section: *section,
                    task,
                    top_pad: if row_idx == 0 { 2.0 } else { 1.0 },
                });
            }
        }
    }

    let mut vlist = quiet_virtual_list(
        ctx.ui,
        "threads-list",
        items.len(),
        38.0,
        ctx.tokens,
        |i| match items[i] {
            DockItem::Header {
                section,
                count,
                top_pad,
                collapsed,
            } => {
                let key = roger_state::features::dock::section_key(section);
                let target = if collapsed { 0.0 } else { 1.0 };
                let header = rows::section_header(dock, section, count, queued_only, false);
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(top_pad, 0.0, 2.0, 0.0))
                            .shrink(0.0),
                    )
                    .with_motion(format!("dock-sec:{key}"), target, target, 160, Ease::Out)
                    .child(header)
            }
            DockItem::Task {
                section,
                task,
                top_pad,
            } => Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::new(top_pad, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(rows::task_row(dock, section, task)),
        },
    );
    vlist.style = LayoutStyle::column()
        .w_full()
        .padding(pad)
        .grow(fill)
        .shrink(1.0)
        .min_h(0.0)
        .clip();
    refreshes(vlist).with_label("Threads")
}

fn footer(dock: &Dock<'_, '_>) -> Option<Element> {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let view = ctx.state.threads_dock_view;
    let visible_count = dock.threads.selection.visible_count;
    let hidden = dock.threads.selection.hidden_history.len();
    let ended = &dock.threads.recent_ended;
    let closed_subthreads = dock.threads.subthreads.values().any(|subs| {
        subs.iter()
            .any(|task| !roger_state::logic::threads::subthreads::is_open_subthread(task))
    });
    if view == ThreadsDockView::Recent && hidden == 0 && ended.is_empty() && !closed_subthreads {
        return None;
    }
    let back = || {
        let hovered = ctx.is_hovered("dock-view-recent") || ctx.is_focused("dock-view-recent");
        let ink = if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted.with_alpha(0.8)
        };
        let mut btn = Element::row(Role::Button)
            .with_test_id("dock-view-recent")
            .with_label(if visible_count > 0 {
                format!("Back to recent ({visible_count})")
            } else {
                "Back to recent".to_string()
            })
            .with_action(UiAction::SetThreadsDockView(ThreadsDockView::Recent))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(6.0, 2.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(tokens.radius_sm)
            .child(label("Back to recent", 10.0, FontWeight::Medium, ink));
        if visible_count > 0 {
            btn = btn.child(label(
                format!("({visible_count})"),
                10.0,
                FontWeight::Medium,
                tokens.text_muted,
            ));
        }
        if hovered {
            btn = btn.with_background(sidebar_row_hover(tokens));
        }
        btn
    };
    let pad = if dock.elevated {
        Edges::xy(8.0, 6.0)
    } else {
        Edges::new(4.0, 2.0, 0.0, 2.0)
    };
    let left = if view == ThreadsDockView::Failed {
        Some(back())
    } else if !ended.is_empty() {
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
        Some(failed)
    } else {
        None
    };
    let right = if view == ThreadsDockView::History {
        Some(back())
    } else if hidden > 0 || closed_subthreads {
        let hovered = ctx.is_hovered("dock-view-history") || ctx.is_focused("dock-view-history");
        let ink = if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted.with_alpha(0.8)
        };
        let text = if hidden > 0 {
            format!("History ({hidden})")
        } else {
            "History".to_string()
        };
        let mut history_btn = link_button(
            ctx,
            "dock-view-history",
            text,
            UiAction::SetThreadsDockView(ThreadsDockView::History),
        );
        history_btn
            .children
            .insert(0, Element::icon(IconKind::History, ink, 11.0));
        Some(history_btn)
    } else {
        None
    };
    let justify = match (&left, &right) {
        (Some(_), Some(_)) => Justify::SpaceBetween,
        (None, Some(_)) => Justify::End,
        _ => Justify::Start,
    };
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .padding(pad)
            .gap(6.0)
            .align(Align::Center)
            .justify(justify)
            .wrapping()
            .min_w(0.0)
            .shrink(0.0),
    );
    if let Some(left) = left {
        row = row.child(left);
    }
    if let Some(right) = right {
        row = row.child(right);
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
    let canvas_width = (ctx.viewport.width - 12.0).max(0.0);
    let layout = compute_threads_dock_layout(canvas_width);
    let elevated = ctx.state.threads_dock_view != ThreadsDockView::Recent;
    let compact = ctx.is_compact();
    let (target_width, lifted) = if compact {
        (ctx.viewport.width - 24.0, false)
    } else if elevated {
        (
            layout.expanded_dock_width,
            layout.lift_expanded_dock_above_launcher,
        )
    } else {
        (layout.dock_width, layout.lift_dock_above_launcher)
    };
    let width = ctx.ui.motion.value("dock:width", target_width);
    let target_bottom = if lifted { ABOVE_LAUNCHER } else { EDGE };
    let bottom = ctx.ui.motion.value("dock:bottom", target_bottom);
    let owned_threads;
    let threads = match ctx.precomputed_dock {
        Some(threads) => threads,
        None => {
            owned_threads = ctx.state.dock_threads();
            &owned_threads
        }
    };
    let crew = ctx.state.crew_identities(threads);
    let active = elevated
        || ctx.hovered_test_id.is_some_and(is_dock_id)
        || ctx.focused_test_id.is_some_and(is_dock_id)
        || ctx.ui.hovered_dock_task().is_some();
    let dock = Dock {
        ctx,
        threads,
        crew,
        prefixes: ctx.state.ticket_prefixes(),
        width: target_width,
        elevated,
        active,
    };
    let slack_open = !compact && crate::features::slack::is_open(ctx);
    let slack_state = match (slack_open, ctx.state.slack_configured()) {
        (true, _) => SlackDockState::Panel,
        (false, true) => SlackDockState::Pill,
        (false, false) => SlackDockState::None,
    };
    let canvas_height = (ctx.viewport.height - TITLEBAR - 6.0).max(0.0);
    let height = if compact {
        (ctx.viewport.height - STRIP_HEIGHT - TAB_BAR_HEIGHT - COMPACT_BOTTOM).max(200.0)
    } else {
        compute_threads_dock_max_height(canvas_height, lifted, slack_state)
    };
    let style = LayoutStyle::column()
        .w(width)
        .shrink(1.0)
        .min_h(0.0)
        .clip();
    let mut card = Element::column(Role::Region)
        .with_style(if compact {
            style.h(height)
        } else {
            style.max_h(height)
        })
        .with_motion("dock:width", target_width, target_width, 180, Ease::Out)
        .with_radius(tokens.radius_lg);
    if elevated {
        card = card
            .with_test_id("threads-history-card")
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_shadow(shadow(tokens));
    } else if matches!(
        ctx.state.canvas_style,
        roger_core::CanvasStyle::Orbit25 | roger_core::CanvasStyle::Orbit25Light
    ) {
        let wash = tokens.bg_chat.with_alpha(0.86);
        card = card.with_background(wash).with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.0,
            spread: 8.0,
            color: wash,
        });
    }
    if compact {
        card = card
            .children(pull_row(ctx))
            .child(status::summary(&dock));
    } else {
        let usage = status::usage(&dock);
        let has_usage = !usage.is_empty();
        card = card.children(usage);
        if elevated && has_usage {
            card = card.child(divider(tokens));
        }
        card = card.child(status::compute(&dock));
    }
    if elevated {
        card = card.child(divider(tokens));
    }
    card = card
        .child(header(&dock))
        .child(body(&dock))
        .children(footer(&dock));
    let sidebar = Element::column(Role::Region)
        .with_test_id("threads-sidebar")
        .with_label("Background threads");
    let inset = if compact {
        AbsoluteInset::new(Some(0.0), Some(12.0), Some(COMPACT_BOTTOM), Some(12.0))
    } else {
        AbsoluteInset::new(
            slack_open.then_some(SLACK_PANEL_TOP),
            Some(EDGE),
            Some(bottom),
            None,
        )
    };
    let outer = if compact {
        width
    } else if slack_open {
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
                .align(if compact { Align::Center } else { Align::End })
                .justify(if compact {
                    Justify::Start
                } else {
                    Justify::End
                }),
        )
        .with_motion("dock:bottom", target_bottom, target_bottom, 180, Ease::Out)
        .children(
            (!compact)
                .then(|| crate::features::slack::section(ctx))
                .flatten(),
        )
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

enum PillMark {
    Dot(Color, bool),
    Icon(IconKind, Color),
}

pub fn collapsed(ctx: &RenderCtx<'_>) -> Element {
    let tokens = ctx.tokens;
    let owned_threads;
    let threads = match ctx.precomputed_dock {
        Some(threads) => threads,
        None => {
            owned_threads = ctx.state.dock_threads();
            &owned_threads
        }
    };
    let crew = ctx.state.crew_identities(threads);
    let strip_task = ctx
        .hovered_test_id
        .and_then(|id| id.strip_prefix("orbit-card-"))
        .and_then(|idx| idx.parse::<usize>().ok())
        .and_then(|idx| threads.cards.get(idx))
        .map(|card| card.task_id.as_str());
    let hovered_crew = ctx
        .hovered_test_id
        .and_then(|id| id.strip_prefix("orbit-bot-"))
        .or(strip_task)
        .and_then(|id| crew.get(id))
        .copied();
    let groups = &threads.selection.all;
    let count =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let cards = threads.cards.len();
    let merging = ctx
        .state
        .tasks
        .iter()
        .filter(|task| {
            task.merge_queued
                && !matches!(
                    task.status,
                    OrchTaskStatus::Testing | OrchTaskStatus::Shipping
                )
        })
        .count();
    let mut segments: Vec<(PillMark, String)> = [
        (
            PillMark::Dot(tokens.warning, false),
            cards,
            count(cards, "card", "cards"),
        ),
        (
            PillMark::Dot(tokens.success, true),
            groups.working.len(),
            format!("{} working", groups.working.len()),
        ),
        (
            PillMark::Dot(tokens.warning, false),
            groups.queued.len(),
            format!("{} queued", groups.queued.len()),
        ),
        (
            PillMark::Dot(tokens.text_muted, false),
            groups.blocked.len(),
            format!("{} blocked", groups.blocked.len()),
        ),
        (
            PillMark::Dot(tokens.warning.with_alpha(0.8), false),
            groups.paused.len(),
            format!("{} paused", groups.paused.len()),
        ),
        (
            PillMark::Icon(IconKind::GitMerge, tokens.accent_text),
            merging,
            format!("{merging} merge queued"),
        ),
    ]
    .into_iter()
    .filter(|(_, n, _)| *n > 0)
    .map(|(mark, _, text)| (mark, text))
    .collect();
    if segments.is_empty() {
        let done =
            threads.selection.visible.completed.len() + threads.selection.visible.ended.len();
        let hidden = threads.selection.hidden_history.len();
        segments.push(if done > 0 {
            (PillMark::Dot(tokens.success, false), format!("{done} done"))
        } else if hidden > 0 {
            (
                PillMark::Icon(IconKind::History, tokens.text_muted),
                format!("History ({hidden})"),
            )
        } else {
            (
                PillMark::Dot(tokens.text_muted, false),
                "Threads".to_string(),
            )
        });
    }
    let summary = segments
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let hovered = ctx.is_hovered("dock-expand-btn");
    let text_ink = if hovered_crew.is_some() {
        tokens.text_strong
    } else if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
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
                .px(9.0)
                .gap(7.0)
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(0.0)
                .clip(),
        )
        .with_radius(999.0);
    if let Some(identity) = hovered_crew {
        let accent = Color::parse_css(identity.accent()).unwrap_or(tokens.accent_text);
        let base_bg = tokens.bg_chat;
        let inv = 1.0 - 0.108;
        let fill = Color::rgba(
            base_bg.r * inv + accent.r * 0.108,
            base_bg.g * inv + accent.g * 0.108,
            base_bg.b * inv + accent.b * 0.108,
            1.0,
        );
        pill = pill
            .with_background(fill)
            .with_border(Border::new(1.0, accent.with_alpha(0.62)))
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 12.0,
                spread: 0.0,
                color: accent.with_alpha(0.26),
            })
            .child(diagonal_hatch(320.0, 28.0, accent.with_alpha(0.113)));
    } else if hovered {
        pill = pill.with_background(sidebar_row_hover(tokens));
    }
    for (index, (mark, text)) in segments.into_iter().enumerate() {
        if index > 0 {
            pill = pill.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(1.0).h(11.0).shrink(0.0))
                    .with_background(tokens.border_medium),
            );
        }
        let icon_el = match mark {
            PillMark::Dot(color, true) => ctx.pulsing(dot(color), Wave::breathing(1.8)),
            PillMark::Dot(color, false) => dot(color),
            PillMark::Icon(icon, color) => Element::icon(icon, color, 11.0),
        };
        pill = pill.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(5.0).align(Align::Center))
                .child(icon_el)
                .child(label(text, 11.0, FontWeight::Medium, text_ink)),
        );
    }
    pill = pill.child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 12.0));
    let canvas_width = (ctx.viewport.width - 12.0).max(0.0);
    let layout = compute_threads_dock_layout(canvas_width);
    let target_bottom = if layout.lift_pill_above_launcher {
        86.0
    } else {
        EDGE
    };
    let bottom = ctx.ui.motion.value("dock-pill:bottom", target_bottom);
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
                .max_w((ctx.viewport.width - EDGE * 2.0).max(0.0))
                .justify(Justify::End)
                .align(Align::End)
                .gap(8.0),
        )
        .with_motion(
            "dock-pill:bottom",
            target_bottom,
            target_bottom,
            180,
            Ease::Out,
        )
        .children(crate::features::slack::section(ctx))
        .children(slack_open.then(|| launcher_clearance(ctx, bottom)))
        .child(pill)
}
