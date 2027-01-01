use super::{sidebar_row_hover, Dock};
use crate::main_view::RenderCtx;
use roger_core::{
    arc_path, Border, Color, CursorKind, DockAction, Ease, Edges, FontKind, FontWeight, IconKind,
    LiveMotion, PaintCommand, PixelSpriteKind, Point, RobotFace, Role, Shadow, Stroke, TextAlign,
    TextStyle, UiAction,
};
use roger_kit::{label, spacer};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchTask, OrchTaskStatus};
use roger_state::features::dock::{can_resume, is_cancellable, section_key};
use crate::features::routing_badge::{classification_badge, BadgeSize};
use roger_protocol::RoutingBadgeParts;
use roger_state::logic::threads::routing_feedback::{
    format_task_routing_badge, task_routing_badge_parts,
};
use roger_state::logic::threads::assignments::{
    is_auto_fix_task, thread_display_title, thread_label, thread_ticket_id,
};
use roger_state::logic::threads::crew::CrewIdentity;
use roger_state::logic::threads::subthreads::{
    describe_group_progress, is_waiting_on_subthreads, is_writer_thread, open_subthreads,
    short_subthread_names, subthread_state, subthread_state_label, SubthreadState,
};
use roger_state::logic::threads::thread_status::describe_thread_status;
use roger_state::logic::threads::threads_hud::{
    can_cancel_merge, describe_merge_pill, describe_task_loop_badge, format_thread_age,
    is_compute_paused_task, LoopBadgeTone, ThreadDockSection,
};

fn step_color(ctx: &RenderCtx<'_>, section: ThreadDockSection) -> Option<Color> {
    let tokens = ctx.tokens;
    Some(match section {
        ThreadDockSection::Plan => tokens.success,
        ThreadDockSection::Decision => tokens.warning,
        ThreadDockSection::Approval => tokens.danger,
        ThreadDockSection::Review => tokens.accent_text,
        _ => return None,
    })
}

fn text_line(text: impl Into<String>, size: f32, weight: FontWeight, line_height: f32, color: Color) -> Element {
    Element::text(
        text,
        TextStyle {
            font: FontKind::Sans,
            size,
            weight,
            line_height,
            color,
            align: TextAlign::Left,
            wrap: false,
        },
    )
}

pub fn section_header(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    count: usize,
    forced_open: bool,
    with_bottom_margin: bool,
) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let key = section_key(section);
    let collapsed = !forced_open && ctx.state.is_section_collapsed(key);
    let id = format!("dock-section-{key}");
    let title = section.label();
    let hovered = !forced_open && (ctx.is_hovered(&id) || ctx.is_focused(&id));
    let muted_ink = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted.with_alpha(0.72)
    };
    let mut style = LayoutStyle::row()
        .w_full()
        .padding(Edges::xy(7.0, 1.0))
        .gap(5.0)
        .align(Align::Center)
        .shrink(0.0);
    if with_bottom_margin {
        style = style.margin(Edges::new(0.0, 0.0, 2.0, 0.0));
    }
    let mut header = Element::row(Role::Button)
        .with_label(format!("{title} {count}"))
        .with_value(if collapsed { "collapsed" } else { "expanded" })
        .with_action(DockAction::ToggleSection(key.to_string()).into())
        .with_disabled(forced_open)
        .with_focusable(!forced_open)
        .with_cursor(if forced_open {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_style(style)
        .with_radius(tokens.radius_sm)
        .child(ctx.rotated_icon(
            format!("dock-sec-chev:{key}"),
            IconKind::ChevronDown,
            muted_ink,
            10.0,
            if collapsed {
                -std::f32::consts::FRAC_PI_2
            } else {
                0.0
            },
            100,
        ));
    if hovered {
        header = header.with_background(sidebar_row_hover(tokens));
    }
    if let Some(color) = step_color(ctx, section) {
        header = header.child(super::dot(color));
    }
    header
        .with_test_id(id)
        .child(
            text_line(title.to_uppercase(), 9.5, FontWeight::SemiBold, 1.45, muted_ink)
                .with_letter_spacing_em(0.06),
        )
        .child(spacer())
        .child(
            text_line(count.to_string(), 9.5, FontWeight::SemiBold, 1.45, muted_ink)
                .with_letter_spacing_em(0.06),
        )
}

pub fn task_row(dock: &Dock<'_, '_>, section: ThreadDockSection, task: &OrchTask) -> Element {
    row(dock, section, task)
}

pub fn section(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    tasks: &[&OrchTask],
    forced_open: bool,
) -> Element {
    let ctx = dock.ctx;
    let key = section_key(section);
    let collapsed = !forced_open && ctx.state.is_section_collapsed(key);
    let title = section.label();
    let header = section_header(dock, section, tasks.len(), forced_open, true);
    let motion_key = format!("dock-sec:{key}");
    let target = if collapsed { 0.0 } else { 1.0 };
    let open_t = ctx.ui.motion.value(&motion_key, target);
    let mut column = Element::column(Role::Region)
        .with_label(title)
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0))
        .with_motion(motion_key, target, target, 160, Ease::Out)
        .child(header);
    if !collapsed || open_t > 0.01 {
        let sliding = open_t < 0.999;
        let children: Vec<Element> = tasks
            .iter()
            .map(|task| {
                let el = row(dock, section, task);
                if !sliding {
                    return el;
                }
                let unfolded_subs = if ctx.state.features.dock.folded.contains(&task.id) {
                    0
                } else {
                    dock.threads
                        .subthreads
                        .get(task.id.as_str())
                        .map_or(0, |subs| {
                            if ctx.state.threads_dock_view == roger_core::ThreadsDockView::History {
                                subs.len()
                            } else {
                                open_subthreads(subs).len()
                            }
                        })
                };
                let est_h = 42.0 + unfolded_subs as f32 * 23.0;
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .max_h((est_h * open_t).max(0.0))
                            .shrink(0.0)
                            .clip(),
                    )
                    .child(el)
            })
            .collect();
        column = column.child(
            Element::column(Role::Region)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .gap(if sliding { open_t } else { 1.0 })
                        .shrink(0.0),
                )
                .children(children),
        );
    }
    column
}

fn needs_card(section: ThreadDockSection) -> bool {
    section.step().is_some()
}

pub fn robot_face_for_task(
    status: OrchTaskStatus,
    needs_card: bool,
    blocked: bool,
) -> RobotFace {
    if blocked || matches!(status, OrchTaskStatus::Paused | OrchTaskStatus::Queued) {
        return RobotFace::Asleep;
    }
    match status {
        OrchTaskStatus::Failed => RobotFace::Failed,
        OrchTaskStatus::Completed => RobotFace::Done,
        OrchTaskStatus::ReadyToShip => RobotFace::Review,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => RobotFace::NeedsYou,
        OrchTaskStatus::Running | OrchTaskStatus::Testing | OrchTaskStatus::Shipping => {
            RobotFace::Working
        }
        _ if needs_card => RobotFace::NeedsYou,
        _ => RobotFace::Idle,
    }
}

pub fn robot_tick(ctx: &RenderCtx<'_>) -> u32 {
    if ctx.ui.motion.reduced {
        return 0;
    }
    let t = ctx.wall_time_sec();
    if t > 0.0 {
        roger_core::robot_tick(t)
    } else {
        ((ctx.state.now_ms.max(0) / 180) % 1_000_000) as u32
    }
}

pub(crate) fn live_spinner(ctx: &RenderCtx<'_>, size: f32, color: Color) -> Element {
    let center = size * 0.5;
    let radius = (size - 1.0) * 0.5;
    let speed = if ctx.ui.motion.reduced {
        std::f32::consts::TAU / 3.0
    } else {
        std::f32::consts::TAU
    };
    let now = ctx.wall_time_sec();
    let center = Point::new(center, center);
    let sweep = std::f32::consts::TAU * 0.75;
    let path = arc_path(center, radius, (now * speed) % std::f32::consts::TAU, sweep);
    let cmd = PaintCommand::Path {
        path: path.into(),
        fill: None,
        stroke: Some(Stroke::new(1.0, color)),
    };
    let mut arc = Element::drawing(vec![cmd])
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));
    if !ctx.ui.motion.reduced {
        let motion = LiveMotion::Arc {
            center,
            radius,
            sweep,
            radians_per_sec: speed,
        };
        arc = arc.with_live(motion, now);
    }
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .child(arc)
}

fn indicator(dock: &Dock<'_, '_>, section: ThreadDockSection, task: &OrchTask) -> Element {
    let tokens = dock.ctx.tokens;
    let live = task.status.is_live();
    let working = task.merge_queued || task.merge_in_progress || is_waiting_on_subthreads(task);
    let slot = |child: Element| {
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(16.0)
                    .h(16.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(child)
    };
    let blocked = section == ThreadDockSection::Blocked;
    if blocked && !live {
        return slot(super::dot(tokens.text_muted.with_alpha(0.7)));
    }
    if let Some(identity) = dock.crew.get(&task.id).filter(|_| {
        needs_card(section) || task.status == OrchTaskStatus::Running
    }) {
        let face = robot_face_for_task(task.status, needs_card(section), blocked);
        return slot(Element::pixel_art(
            PixelSpriteKind::CrewSprite {
                bot: identity.bot as u8,
                palette: identity.palette as u8,
                face,
                tick: robot_tick(dock.ctx),
                calm: false,
                centered: true,
                reduced: dock.ctx.ui.motion.reduced,
            },
            16.0,
        ));
    }
    if live || working {
        return slot(live_spinner(dock.ctx, 10.0, tokens.text_primary.with_alpha(0.75)));
    }
    slot(super::dot(match task.status {
        OrchTaskStatus::ReadyToShip => tokens.warning,
        OrchTaskStatus::Paused | OrchTaskStatus::Queued => tokens.warning.with_alpha(0.8),
        OrchTaskStatus::Completed => tokens.success.with_alpha(0.85),
        OrchTaskStatus::Failed => tokens.danger,
        _ => tokens.text_muted,
    }))
}

fn tag(text: &str, color: Color, tooltip: Option<&str>) -> Element {
    let mut tag = Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(16.0)
                .px(5.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(0.0)
                .clip(),
        )
        .with_background(color.with_alpha(0.14))
        .with_radius(4.0)
        .child(label(text, 10.0, FontWeight::Medium, color).ellipsis());
    if let Some(tooltip) = tooltip {
        tag = tag.with_tooltip(tooltip);
    }
    tag
}

fn compute_resume_badge(ctx: &RenderCtx<'_>, task: &OrchTask, busy: bool) -> Element {
    let tokens = ctx.tokens;
    let id = format!("task-start-{}", task.id);
    let active = ctx.is_hovered(&id) || ctx.is_focused(&id);
    let tooltip = "Resume now (override compute pause for this turn)";
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(tooltip)
        .with_tooltip(tooltip)
        .with_action(DockAction::StartNow(task.id.clone()).into())
        .with_disabled(busy)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .h(16.0)
                .px(5.0)
                .gap(3.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.warning.with_alpha(if active { 0.28 } else { 0.20 }))
        .with_border(Border::new(
            1.0,
            tokens.warning.with_alpha(if active { 0.72 } else { 0.48 }),
        ))
        .with_radius(4.0)
        .child(Element::icon(IconKind::Play, tokens.warning, 8.0))
        .child(label("Resume now", 10.0, FontWeight::SemiBold, tokens.warning))
}

fn badges(dock: &Dock<'_, '_>, task: &OrchTask, open_row: bool) -> Vec<Element> {
    let tokens = dock.ctx.tokens;
    let open = task.merged_at.as_deref().is_none_or(str::is_empty)
        && task.acknowledged_at.as_deref().is_none_or(str::is_empty);
    let mut badges = Vec::new();
    if is_auto_fix_task(task) {
        badges.push(tag("Auto-fix", tokens.accent_text, None));
    }
    if dock.ctx.state.is_autonomous(&task.id)
        && open
        && !matches!(
            task.status,
            OrchTaskStatus::Cancelled | OrchTaskStatus::Completed
        )
    {
        let turbo = dock.ctx.state.is_turbo(&task.id);
        let color = if turbo {
            tokens.warning
        } else {
            tokens.accent_text
        };
        badges.push(tag(dock.ctx.state.autonomy_tag(&task.id), color, None));
    }
    if let Some(badge) = describe_task_loop_badge(task).filter(|_| open) {
        let color = match badge.tone {
            LoopBadgeTone::Accent => tokens.accent_text,
            LoopBadgeTone::Success => tokens.success,
            LoopBadgeTone::Warning => tokens.warning,
            LoopBadgeTone::Danger => tokens.danger,
            LoopBadgeTone::Neutral => tokens.text_secondary,
        };
        badges.push(tag(&badge.label, color, Some(&badge.detail)));
    }
    if is_compute_paused_task(task) {
        if open_row {
            badges.push(compute_resume_badge(
                dock.ctx,
                task,
                dock.ctx.state.is_thread_busy(&task.id),
            ));
        } else {
            badges.push(tag("Paused · Compute", tokens.warning, None));
        }
    }
    let resolved_node = task
        .node_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .or_else(|| {
            let id = task
                .node_id
                .as_deref()
                .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("local"))?;
            dock.ctx
                .state
                .workers
                .iter()
                .find(|w| w.id == id)
                .map(|w| w.name.as_str())
                .or_else(|| {
                    dock.ctx
                        .state
                        .features
                        .settings
                        .hub
                        .workers
                        .iter()
                        .find(|w| w.id == id)
                        .map(|w| w.name.as_str())
                })
        });
    if let Some(node) = resolved_node {
        let mut node_tag = tag(
            node,
            tokens.text_secondary,
            Some(&format!("Runs on {node}")),
        );
        node_tag.style = node_tag.style.max_w(100.0).min_w(0.0).clip();
        badges.push(node_tag);
    }
    badges
}

fn meta(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    task: &OrchTask,
    open_subs: &[&OrchTask],
    detail_color: Color,
) -> Option<DetailSpec> {
    let state = dock.ctx.state;
    if section == ThreadDockSection::Blocked {
        return Some(DetailSpec::Plain(
            state.blocked_row_detail(task),
            detail_color,
            false,
        ));
    }
    if section == ThreadDockSection::Queued {
        if let Some(reason) = task.queue_reason.as_deref().filter(|r| !r.is_empty()) {
            return Some(DetailSpec::Plain(
                reason.to_string(),
                detail_color,
                false,
            ));
        }
        if is_compute_paused_task(task) {
            return Some(DetailSpec::Plain(
                "Paused for compute — will resume automatically".to_string(),
                detail_color,
                false,
            ));
        }
    }
    if !open_subs.is_empty() {
        return Some(DetailSpec::Plain(
            describe_group_progress(task, open_subs),
            detail_color,
            true,
        ));
    }
    let models = state.features.settings.models.as_ref();
    let route = format_task_routing_badge(task, models);
    if route.is_empty() {
        return None;
    }
    let parts = task_routing_badge_parts(task, state.settings.as_ref(), models);
    if section != ThreadDockSection::Working && !needs_card(section) {
        return Some(DetailSpec::Classification {
            prefix: None,
            prefix_color: detail_color,
            parts,
        });
    }
    let status = if task.merge_queued {
        describe_thread_status(&OrchTask {
            merge_queued: false,
            ..task.clone()
        })
        .label
    } else {
        describe_thread_status(task).label
    };
    Some(DetailSpec::Classification {
        prefix: Some(format!("{status} · ")),
        prefix_color: detail_color,
        parts,
    })
}

#[derive(Clone, Copy)]
enum PillTone {
    Amber,
    Neutral,
    CancelMerge,
    ShowNow,
}

struct Pill<'a> {
    id: String,
    text: &'a str,
    name: String,
    tooltip: &'a str,
    icon: Option<IconKind>,
    action: UiAction,
    tone: PillTone,
    margin_right: f32,
}

fn pill(ctx: &RenderCtx<'_>, pill: Pill<'_>, busy: bool) -> Element {
    let tokens = ctx.tokens;
    let active = ctx.is_hovered(&pill.id) || ctx.is_focused(&pill.id);
    let (color, bg, border) = match pill.tone {
        PillTone::Amber => (
            tokens.warning,
            if active {
                tokens.warning.with_alpha(0.22)
            } else {
                tokens.warning.with_alpha(0.14)
            },
            if active {
                tokens.warning.with_alpha(0.62)
            } else {
                tokens.warning.with_alpha(0.42)
            },
        ),
        PillTone::Neutral => (
            tokens.text_primary,
            if active {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            },
            if active {
                tokens.border_strong
            } else {
                tokens.border_medium
            },
        ),
        PillTone::CancelMerge => {
            if active {
                (
                    tokens.danger,
                    tokens.danger.with_alpha(0.14),
                    tokens.danger.with_alpha(0.48),
                )
            } else {
                (tokens.text_primary, tokens.bg_surface, tokens.border_medium)
            }
        }
        PillTone::ShowNow => (
            tokens.text_primary,
            if active {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            },
            tokens.border_medium,
        ),
    };
    let (px, font_size) = match pill.tone {
        PillTone::ShowNow => (7.0, 10.0),
        _ => (6.0, 9.5),
    };
    let mut style = LayoutStyle::row()
        .h(18.0)
        .px(px)
        .gap(3.0)
        .align(Align::Center)
        .shrink(0.0);
    if pill.margin_right > 0.0 {
        style = style.margin(Edges::new(0.0, pill.margin_right, 0.0, 0.0));
    }
    let mut button = Element::row(Role::Button)
        .with_label(pill.name)
        .with_action(pill.action)
        .with_disabled(busy)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip(pill.tooltip)
        .with_style(style)
        .with_background(bg)
        .with_border(Border::new(1.0, border))
        .with_radius(999.0);
    if let Some(icon) = pill.icon {
        button = button.child(Element::icon(icon, color, 8.0));
    }
    let label_el = label(pill.text, font_size, FontWeight::SemiBold, color);
    let label_el = match pill.tone {
        PillTone::ShowNow => label_el,
        _ => label_el.with_letter_spacing_em(0.02),
    };
    button.with_test_id(pill.id).child(label_el)
}

fn start_now(ctx: &RenderCtx<'_>, task: &OrchTask, busy: bool, margin_right: f32) -> Element {
    let paused = is_compute_paused_task(task);
    let (text, tooltip) = if paused {
        (
            "Resume now",
            "Resume now (override compute pause for this turn)",
        )
    } else {
        ("Start now", "Start queued thread now")
    };
    pill(
        ctx,
        Pill {
            id: format!("task-start-{}", task.id),
            text,
            name: if paused {
                tooltip.to_string()
            } else {
                text.to_string()
            },
            tooltip,
            icon: Some(IconKind::Play),
            action: DockAction::StartNow(task.id.clone()).into(),
            tone: PillTone::Amber,
            margin_right,
        },
        busy,
    )
}

fn resume(ctx: &RenderCtx<'_>, task: &OrchTask, busy: bool, margin_right: f32) -> Element {
    pill(
        ctx,
        Pill {
            id: format!("task-resume-{}", task.id),
            text: "Resume",
            name: "Resume".to_string(),
            tooltip: "Resume thread",
            icon: Some(IconKind::Play),
            action: DockAction::Resume(task.id.clone()).into(),
            tone: PillTone::Amber,
            margin_right,
        },
        busy,
    )
}

fn merge_pill(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let tokens = ctx.tokens;
    let merge = describe_merge_pill(task)?;
    Some(
        Element::row(Role::Badge)
            .with_test_id(format!("task-merge-{}", task.id))
            .with_label(merge.label)
            .with_tooltip(merge.title)
            .with_style(
                LayoutStyle::row()
                    .h(18.0)
                    .px(6.0)
                    .margin(Edges::new(0.0, 4.0, 0.0, 0.0))
                    .gap(3.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.accent_soft)
            .with_border(Border::new(1.0, tokens.accent_border))
            .with_radius(999.0)
            .child(Element::icon(IconKind::GitMerge, tokens.accent_text, 9.0))
            .child(
                label(merge.label, 9.5, FontWeight::SemiBold, tokens.accent_text)
                    .with_letter_spacing_em(0.02),
            ),
    )
}

fn resting_pill(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    task: &OrchTask,
    subject: &str,
) -> Option<Element> {
    let ctx = dock.ctx;
    let busy = ctx.state.is_thread_busy(&task.id);
    let has_card = dock.threads.card_index(&task.id).is_some();
    let blocked = section == ThreadDockSection::Blocked;
    let resumable = can_resume(task, has_card);
    if blocked {
        let id = &task.id;
        return Some(pill(
            ctx,
            Pill {
                id: format!("blocked-why-{id}"),
                text: "Why?",
                name: format!("Why is {subject} blocked?"),
                tooltip: "See why this thread is blocked",
                icon: None,
                action: UiAction::OpenBlockedCard(id.clone()),
                tone: PillTone::Neutral,
                margin_right: 4.0,
            },
            false,
        ));
    }
    if let Some(merge) = merge_pill(ctx, task) {
        return Some(merge);
    }
    if resumable {
        return Some(resume(ctx, task, busy, 4.0));
    }
    None
}

fn hover_actions(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    task: &OrchTask,
    subject: &str,
) -> Vec<Element> {
    let ctx = dock.ctx;
    let busy = ctx.state.is_thread_busy(&task.id);
    let has_card = dock.threads.card_index(&task.id).is_some();
    let blocked = section == ThreadDockSection::Blocked;
    let queued = section == ThreadDockSection::Queued;
    let resumable = can_resume(task, has_card);
    let mut shown = Vec::new();
    if blocked {
        let id = &task.id;
        shown.push(pill(
            ctx,
            Pill {
                id: format!("blocked-start-{id}"),
                text: "Start anyway",
                name: format!("Start {subject} anyway"),
                tooltip: "Start this blocked thread anyway",
                icon: Some(IconKind::Play),
                action: UiAction::StartBlockedThread(id.clone()),
                tone: PillTone::Amber,
                margin_right: 2.0,
            },
            busy,
        ));
    } else if queued && !is_compute_paused_task(task) {
        shown.push(start_now(ctx, task, busy, 2.0));
    } else if can_cancel_merge(task) {
        shown.push(pill(
            ctx,
            Pill {
                id: format!("task-cancel-merge-{}", task.id),
                text: "Cancel merge",
                name: "Cancel merge".to_string(),
                tooltip: "Cancel automatic merge",
                icon: None,
                action: DockAction::CancelMerge(task.id.clone()).into(),
                tone: PillTone::CancelMerge,
                margin_right: 2.0,
            },
            busy,
        ));
    } else if let Some(merge) = merge_pill(ctx, task) {
        shown.push(merge);
    } else if resumable {
        shown.push(resume(ctx, task, busy, 2.0));
    }
    let (name, tooltip, icon, action) = if is_cancellable(task.status) {
        (
            format!("Cancel thread {subject}"),
            "Cancel thread",
            IconKind::X,
            DockAction::Cancel(task.id.clone()),
        )
    } else {
        (
            format!("Remove thread {subject}"),
            "Remove thread",
            IconKind::Trash2,
            DockAction::Remove(task.id.clone()),
        )
    };
    shown.push(
        super::small_button(
            ctx,
            &format!("task-end-{}", task.id),
            &name,
            icon,
            11.0,
            action.into(),
        )
        .with_disabled(busy)
        .with_tooltip(tooltip)
        .guard_presses(task.id.clone()),
    );
    if blocked {
        let id = &task.id;
        shown.push(pill(
            ctx,
            Pill {
                id: format!("blocked-why-{id}"),
                text: "Why?",
                name: format!("Why is {subject} blocked?"),
                tooltip: "See why this thread is blocked",
                icon: None,
                action: UiAction::OpenBlockedCard(id.clone()),
                tone: PillTone::Neutral,
                margin_right: 0.0,
            },
            false,
        ));
    }
    shown
}

fn row_is_open(ctx: &RenderCtx<'_>, task_id: &str) -> bool {
    [
        "task-row",
        "task-start",
        "task-resume",
        "task-end",
        "task-cancel-merge",
        "task-merge",
        "blocked-why",
        "blocked-start",
        "task-dismiss",
    ]
    .iter()
    .any(|prefix| {
        let id = format!("{prefix}-{task_id}");
        ctx.is_hovered(&id) || ctx.is_focused(&id)
    })
}

fn blend(base: Color, top: Color, alpha: f32) -> Color {
    let inv = 1.0 - alpha;
    Color::rgba(
        base.r * inv + top.r * alpha,
        base.g * inv + top.g * alpha,
        base.b * inv + top.b * alpha,
        1.0,
    )
}

fn menu_is_open(ctx: &RenderCtx<'_>) -> bool {
    ctx.ui
        .popovers
        .anchor(roger_state::features::dock::DOCK_MENU)
        .is_some()
}

fn row_is_crew_highlighted(dock: &Dock<'_, '_>, task_id: &str) -> Option<CrewIdentity> {
    if menu_is_open(dock.ctx) {
        return None;
    }
    let identity = dock.crew.get(task_id).copied()?;
    let ctx = dock.ctx;
    let strip_hovered = ctx
        .hovered_test_id
        .and_then(|id| id.strip_prefix("orbit-card-"))
        .and_then(|idx| idx.parse::<usize>().ok())
        .and_then(|idx| dock.threads.cards.get(idx))
        .is_some_and(|card| card.task_id == task_id);
    let hovered = ctx.ui.hovered_dock_task() == Some(task_id)
        || ctx.is_hovered(&format!("orbit-bot-{task_id}"))
        || strip_hovered
        || ctx.is_focused(&format!("task-row-{task_id}"));
    (hovered && ctx.state.canvas_tracks_thread(task_id)).then_some(identity)
}

enum DetailSpec {
    Plain(String, Color, bool),
    Split {
        prefix: String,
        prefix_color: Color,
        rest: String,
        rest_color: Color,
    },
    Classification {
        prefix: Option<String>,
        prefix_color: Color,
        parts: RoutingBadgeParts,
    },
}

struct Line<'a> {
    task: &'a OrchTask,
    badges: Vec<Element>,
    ticket: Option<String>,
    title: String,
    detail: Option<DetailSpec>,
    age: Option<String>,
    crew_tag: Option<(&'static str, Color)>,
    trailing_opacity: f32,
    indicator: Element,
    selected: bool,
    crew_highlighted: bool,
}

fn title_parts(dock: &Dock<'_, '_>, task: &OrchTask) -> (Option<String>, String) {
    let title = thread_display_title(task, &dock.prefixes).to_string();
    let ticket = thread_ticket_id(task, &dock.prefixes);
    (ticket, title)
}

fn main_part(dock: &Dock<'_, '_>, line: Line<'_>) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let id = format!("task-row-{}", line.task.id);
    let title_color = if line.crew_highlighted {
        tokens.text_strong
    } else {
        tokens.text_primary
    };
    let title_lh = 16.0 / 11.0;
    let mut title_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .h(16.0)
                .gap(4.0)
                .align(Align::Center)
                .clip(),
        )
        .children(line.badges);
    if let Some(ticket) = line.ticket {
        let mut ticket_el = text_line(
            format!("{ticket}: "),
            11.0,
            FontWeight::Medium,
            title_lh,
            tokens.text_secondary,
        )
        .ellipsis();
        ticket_el.style.flex_shrink = 1.0;
        let mut title_el =
            text_line(line.title, 11.0, FontWeight::Medium, title_lh, title_color).ellipsis();
        title_el.style.flex_shrink = 1000.0;
        let pair = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .align(Align::Center)
                    .clip(),
            )
            .child(ticket_el)
            .child(title_el);
        title_row = title_row.child(pair);
    } else {
        title_row = title_row
            .child(text_line(line.title, 11.0, FontWeight::Medium, title_lh, title_color).ellipsis());
    }
    let mut text = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(1.0)
                .clip(),
        )
        .child(title_row);
    if let Some(detail) = line.detail {
        let flagged = matches!(
            detail,
            DetailSpec::Plain(_, _, true) | DetailSpec::Classification { .. }
        ) && ctx.state.is_model_flagged(&line.task.id);
        let mut detail_row = Element::row(Role::Region).with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .gap(if flagged { 3.0 } else { 0.0 })
                .align(Align::Center)
                .clip(),
        );
        if flagged {
            detail_row = detail_row.child(
                Element::icon(IconKind::Flag, tokens.warning, 8.0)
                    .with_label("Model routing flagged"),
            );
        }
        match detail {
            DetailSpec::Plain(body, color, is_model) => {
                let ink = if flagged { tokens.spark } else { color };
                let weight = if is_model {
                    FontWeight::Medium
                } else {
                    FontWeight::Regular
                };
                let mut line_el = text_line(body, 9.5, weight, 1.25, ink);
                if is_model {
                    line_el = line_el.with_letter_spacing_em(0.01);
                }
                detail_row = detail_row.child(line_el.ellipsis());
            }
            DetailSpec::Split {
                prefix,
                prefix_color,
                rest,
                rest_color,
            } => {
                detail_row = detail_row
                    .child(
                        text_line(prefix, 9.5, FontWeight::Regular, 1.25, prefix_color)
                            .with_style(LayoutStyle::default().shrink(0.0)),
                    )
                    .child(text_line(rest, 9.5, FontWeight::Regular, 1.25, rest_color).ellipsis());
            }
            DetailSpec::Classification {
                prefix,
                prefix_color,
                parts,
            } => {
                if let Some(prefix) = prefix {
                    detail_row = detail_row.child(
                        text_line(prefix, 9.5, FontWeight::Regular, 1.25, prefix_color)
                            .with_style(LayoutStyle::default().shrink(0.0)),
                    );
                }
                detail_row = detail_row.child(classification_badge(&parts, tokens, BadgeSize::Compact));
            }
        }
        text = text.child(detail_row);
    }
    let indicator_slot = Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w(16.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(line.indicator);
    let has_card = dock.threads.cards.iter().any(|card| {
        !matches!(
            card.kind,
            roger_state::DeckCardKind::Blocked | roger_state::DeckCardKind::Thread
        ) && card.task_ids().any(|tid| tid == line.task.id)
    });
    let tooltip = format!(
        "{} · Right-click for options",
        ctx.state
            .thread_row_tooltip(line.task, &dock.prefixes, has_card)
    );
    let mut main = Element::row(Role::ListItem)
        .with_test_id(id)
        .with_label(line.task.title.clone())
        .with_normal_tracking()
        .with_tooltip(tooltip)
        .with_selected(line.selected)
        .with_action(DockAction::Open(line.task.id.clone()).into())
        .on_shift_click(DockAction::Attach(line.task.id.clone()).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .min_h(26.0)
                .padding(Edges::xy(7.0, 5.0))
                .gap(7.0)
                .align(Align::Stretch),
        )
        .with_radius(tokens.radius_sm)
        .child(indicator_slot)
        .child(text);
    if let Some(count) = progress_count(line.task) {
        main = main.child(
            Element::row(Role::Region)
                .with_test_id(format!("task-progress-{}", line.task.id))
                .with_label(format!("{count} steps done"))
                .with_style(LayoutStyle::row().h(16.0).align(Align::Center).shrink(0.0))
                .child(text_line(
                    count,
                    9.5,
                    FontWeight::Medium,
                    1.25,
                    tokens.text_muted,
                )),
        );
    }
    if let Some((bot_name, accent)) = line.crew_tag {
        let tag = Element::row(Role::Badge)
            .with_style(
                LayoutStyle::row()
                    .padding(Edges::xy(5.0, 1.0))
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(accent.with_alpha(0.16))
            .with_border(Border::new(1.0, accent.with_alpha(0.55)))
            .with_radius(3.0)
            .child(
                Element::text(
                    bot_name.to_uppercase(),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 9.0,
                        weight: FontWeight::SemiBold,
                        line_height: 1.3,
                        color: accent,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                )
                .with_letter_spacing_em(0.04),
            );
        let mut tag_wrap = Element::column(Role::Region)
            .with_style(LayoutStyle::column().justify(Justify::Start).shrink(0.0))
            .child(tag);
        if line.trailing_opacity < 0.999 {
            tag_wrap = tag_wrap.with_effects(line.trailing_opacity, 0.0, 0.0);
        }
        main = main.child(tag_wrap);
    } else if let Some(age) = line.age {
        let mut age_wrap = Element::column(Role::Region)
            .with_style(LayoutStyle::column().justify(Justify::Start).shrink(0.0))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().h(16.0).align(Align::Center).shrink(0.0))
                    .child(text_line(
                        age,
                        10.0,
                        FontWeight::Regular,
                        1.45,
                        tokens.text_muted,
                    )),
            );
        if line.trailing_opacity < 0.999 {
            age_wrap = age_wrap.with_effects(line.trailing_opacity, 0.0, 0.0);
        }
        main = main.child(age_wrap);
    }
    main
}

fn progress_count(task: &OrchTask) -> Option<String> {
    if !task.status.is_live() || task.steps.is_empty() {
        return None;
    }
    let done = task.steps.iter().filter(|s| s.state.is_done()).count();
    Some(format!("{done}/{}", task.steps.len()))
}

fn is_selected(ctx: &RenderCtx<'_>, dock: &Dock<'_, '_>, task_id: &str) -> bool {
    if ctx.state.canvas_mode != roger_core::CanvasMode::Cards {
        return false;
    }
    let Some(card) = dock.threads.cards.get(ctx.state.selected_deck_index) else {
        return false;
    };
    card.task_ids().any(|id| id == task_id)
        || ctx
            .state
            .card_thread(card)
            .is_some_and(|t| t.id == task_id)
}

fn corner_brackets(accent: Color) -> [Element; 4] {
    let bar = |inset: AbsoluteInset, w: f32, h: f32| {
        Element::container(Role::Region)
            .with_style(LayoutStyle::default().pos_absolute(inset).w(w).h(h))
            .with_background(accent)
    };
    [
        bar(AbsoluteInset::tl(0.0, 0.0), 6.0, 1.5),
        bar(AbsoluteInset::tl(0.0, 0.0), 1.5, 6.0),
        bar(AbsoluteInset::br(0.0, 0.0), 6.0, 1.5),
        bar(AbsoluteInset::br(0.0, 0.0), 1.5, 6.0),
    ]
}

fn shell(
    dock: &Dock<'_, '_>,
    task: &OrchTask,
    main: Element,
    crew_identity: Option<CrewIdentity>,
) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let open = row_is_open(ctx, &task.id);
    let linked = ctx.is_hovered(&format!("orbit-bot-{}", task.id));
    let menu_open = ctx.state.features.dock.menu_task.as_deref() == Some(task.id.as_str())
        && ctx
            .ui
            .popovers
            .anchor(roger_state::features::dock::DOCK_MENU)
            .is_some();
    let selected = is_selected(ctx, dock, &task.id);
    let mut row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(26.0)
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .on_context(DockAction::OpenMenu(task.id.clone()).into());
    if let Some(identity) = crew_identity {
        let accent = Color::parse_css(identity.accent()).unwrap_or(tokens.accent_text);
        let base_bg = if dock.elevated {
            tokens.bg_surface
        } else {
            tokens.bg_chat
        };
        row = row
            .with_background(blend(base_bg, accent, 0.117))
            .with_border(Border::new(1.0, accent.with_alpha(0.58)))
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 0.0,
                blur: 12.0,
                spread: 0.0,
                color: accent.with_alpha(0.22),
            })
            .child(super::diagonal_hatch(
                dock.width,
                44.0,
                accent.with_alpha(0.125),
            ))
            .child(main)
            .children(corner_brackets(accent));
    } else {
        row = row.child(main);
        if selected || open || linked || menu_open {
            row = row.with_background(sidebar_row_hover(tokens));
            if menu_open {
                row = row.with_border(Border::new(1.0, tokens.border_subtle));
            }
        }
    }
    row
}

fn row(dock: &Dock<'_, '_>, section: ThreadDockSection, task: &OrchTask) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let history = ctx.state.threads_dock_view == roger_core::ThreadsDockView::History;
    let subs: Vec<&OrchTask> = dock
        .threads
        .subthreads
        .get(task.id.as_str())
        .map(|subs| {
            if history {
                subs.clone()
            } else {
                open_subthreads(subs)
            }
        })
        .unwrap_or_default();
    let open_subs = open_subthreads(&subs);
    let subject = thread_label(task, &dock.prefixes);
    let open_row = !menu_is_open(ctx) && row_is_open(ctx, &task.id);
    let hover_key = format!("dock-row-hover:{}", task.id);
    let hover_target = if open_row { 1.0 } else { 0.0 };
    let hover_t = ctx.ui.motion.value(&hover_key, hover_target);
    let crew_highlight = row_is_crew_highlighted(dock, &task.id);
    let settled = matches!(
        section,
        ThreadDockSection::Completed | ThreadDockSection::Ended
    );
    let has_merge_pill = describe_merge_pill(task).is_some();
    let age = (settled && !has_merge_pill).then(|| format_thread_age(task, ctx.state.now_ms));
    let crew_tag = crew_highlight.filter(|_| !has_merge_pill).map(|id| {
        (
            id.bot.name(),
            Color::parse_css(id.accent()).unwrap_or(tokens.accent_text),
        )
    });
    let detail_color = if let Some(id) = crew_highlight {
        let accent = Color::parse_css(id.accent()).unwrap_or(tokens.accent_text);
        blend(tokens.text_primary, accent, 0.78)
    } else if open_row {
        tokens.text_secondary.with_alpha(0.95)
    } else {
        tokens.text_muted.with_alpha(0.72)
    };
    let (ticket, title) = title_parts(dock, task);
    let line = Line {
        task,
        badges: badges(dock, task, open_row),
        ticket,
        title,
        detail: meta(dock, section, task, &open_subs, detail_color),
        age,
        crew_tag,
        trailing_opacity: 1.0 - hover_t,
        indicator: indicator(dock, section, task),
        selected: is_selected(ctx, dock, &task.id),
        crew_highlighted: crew_highlight.is_some(),
    };
    let resting = resting_pill(dock, section, task, &subject);
    let mut top = shell(dock, task, main_part(dock, line), crew_highlight)
        .with_motion(hover_key, hover_target, hover_target, 100, Ease::Out);
    if let Some(mut rest_el) = resting {
        if subs.is_empty() && (open_row || hover_t > 0.01) {
            if open_row {
                rest_el.test_id = None;
                rest_el.action = None;
                rest_el.focusable = false;
            }
            rest_el = rest_el.with_effects(1.0 - hover_t, 0.0, 0.0);
        }
        top = top.child(rest_el);
    }
    if open_row || (subs.is_empty() && hover_t > 0.01) {
        let mut row_actions = hover_actions(dock, section, task, &subject);
        if !open_row {
            for act in &mut row_actions {
                act.test_id = None;
                act.action = None;
                act.focusable = false;
            }
        }
        if subs.is_empty() {
            let base_bg = if dock.elevated {
                tokens.bg_surface
            } else {
                tokens.bg_chat
            };
            let fade_bg = if let Some(id) = crew_highlight {
                let accent = Color::parse_css(id.accent()).unwrap_or(tokens.accent_text);
                blend(base_bg, accent, 0.16)
            } else {
                blend(base_bg, tokens.text_primary, 0.045)
            };
            let mut overlay = if section == ThreadDockSection::Queued
                && !is_compute_paused_task(task)
            {
                let mut actions = row_actions;
                let pill_shadow = Shadow {
                    offset_x: 0.0,
                    offset_y: 2.0,
                    blur: 10.0,
                    spread: 2.0,
                    color: tokens.shadow_pop,
                };
                let pill_surface = blend(base_bg, tokens.text_primary, 0.06);
                if let Some(first) = actions.first_mut() {
                    let active = ctx.is_hovered(&format!("task-start-{}", task.id))
                        || ctx.is_focused(&format!("task-start-{}", task.id));
                    first.background = Some(blend(
                        base_bg,
                        tokens.warning,
                        if active { 0.26 } else { 0.18 },
                    ));
                    first.shadow = Some(pill_shadow);
                }
                if let Some(second) = actions.get_mut(1) {
                    let active = ctx.is_hovered(&format!("task-end-{}", task.id))
                        || ctx.is_focused(&format!("task-end-{}", task.id));
                    second.background = Some(if active {
                        tokens.bg_surface_hover
                    } else {
                        pill_surface
                    });
                    second.border = Some(Border::new(1.0, tokens.border_subtle));
                    second.shadow = Some(Shadow {
                        offset_x: 0.0,
                        offset_y: 2.0,
                        blur: 8.0,
                        spread: 1.0,
                        color: tokens.shadow_pop,
                    });
                }
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::new(
                                Some(0.0),
                                Some(4.0),
                                Some(0.0),
                                None,
                            ))
                            .gap(2.0)
                            .align(Align::Center),
                    )
                    .children(actions)
            } else {
                let fade_strip = |alpha: f32, w: f32| {
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(w).h(22.0).shrink(0.0))
                        .with_background(fade_bg.with_alpha(alpha))
                };
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::new(
                                Some(0.0),
                                Some(3.0),
                                Some(0.0),
                                None,
                            ))
                            .align(Align::Center),
                    )
                    .child(fade_strip(0.08, 2.0))
                    .child(fade_strip(0.23, 2.0))
                    .child(fade_strip(0.38, 2.0))
                    .child(fade_strip(0.54, 2.0))
                    .child(fade_strip(0.69, 2.0))
                    .child(fade_strip(0.85, 2.0))
                    .child(fade_strip(0.96, 1.0))
                    .child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .h(22.0)
                                    .padding(Edges::new(0.0, 0.0, 0.0, 3.0))
                                    .gap(1.0)
                                    .align(Align::Center),
                            )
                            .with_background(fade_bg)
                            .with_radii(roger_core::CornerRadii {
                                tl: 0.0,
                                tr: tokens.radius_sm,
                                br: tokens.radius_sm,
                                bl: 0.0,
                            })
                            .children(row_actions),
                    )
            };
            if hover_t < 0.999 {
                overlay = overlay.with_effects(hover_t, 0.0, 0.0);
            }
            top = top.child(overlay);
        } else {
            top = top.children(row_actions);
        }
    }
    let can_show_now = is_waiting_on_subthreads(task)
        && task.machine_run.is_none()
        && !open_subs.iter().any(|sub| is_writer_thread(sub))
        && open_subs
            .iter()
            .any(|sub| subthread_state(sub) == SubthreadState::Ready);
    if can_show_now {
        top = top.child(pill(
            ctx,
            Pill {
                id: format!("task-show-{}", task.id),
                text: "Show now",
                name: "Show now".to_string(),
                tooltip: "Compare what is ready now and let the rest finish",
                icon: None,
                action: DockAction::ShowResults(task.id.clone()).into(),
                tone: PillTone::ShowNow,
                margin_right: 0.0,
            },
            ctx.state.is_thread_busy(&task.id),
        ));
    }
    if subs.is_empty() {
        return top;
    }
    let folded = ctx.state.features.dock.folded.contains(&task.id);
    let verb = if folded { "Show" } else { "Hide" };
    let mut fold_btn = super::small_button(
        ctx,
        &format!("task-fold-{}", task.id),
        &format!("{verb} sub-threads of {subject}"),
        IconKind::ChevronDown,
        11.0,
        DockAction::ToggleSubthreads(task.id.clone()).into(),
    );
    if folded {
        if let Some(icon) = fold_btn.children.pop() {
            fold_btn = fold_btn.child(icon.with_rotation(-std::f32::consts::FRAC_PI_2));
        }
    }
    top = top.child(fold_btn);
    let mut group = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(top);
    if !folded {
        let names = short_subthread_names(&subs);
        group = group.child(
            Element::column(Role::List)
                .with_label(format!("Sub-threads of {subject}"))
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::new(0.0, 0.0, 3.0, 0.0))
                        .shrink(0.0),
                )
                .children(
                    subs.iter()
                        .zip(names)
                        .map(|(sub, name)| sub_row(dock, sub, name)),
                ),
        );
    }
    group
}

fn sub_row(dock: &Dock<'_, '_>, task: &OrchTask, name: &str) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let has_card = dock.threads.card_index(&task.id).is_some();
    let closed = task.acknowledged_at.as_deref().is_some_and(|s| !s.is_empty());
    let color = match subthread_state(task) {
        SubthreadState::Ready if !closed => tokens.success.with_alpha(0.85),
        SubthreadState::Updating => tokens.accent_text,
        SubthreadState::Asking => tokens.warning.with_alpha(0.8),
        _ if task.status == OrchTaskStatus::Failed => tokens.danger,
        _ => tokens.text_muted,
    };
    let id = format!("task-row-{}", task.id);
    let hovered = ctx.is_hovered(&id)
        || ctx.is_focused(&id)
        || ctx.is_hovered(&format!("orbit-bot-{}", task.id))
        || is_selected(ctx, dock, &task.id);
    let mut button = Element::row(Role::ListItem)
        .with_label(task.title.clone())
        .with_normal_tracking()
        .with_action(DockAction::Open(task.id.clone()).into())
        .with_tooltip(format!(
            "{} · Right-click for options",
            ctx.state
                .thread_row_tooltip(task, &dock.prefixes, has_card)
        ))
        .on_shift_click(DockAction::Attach(task.id.clone()).into())
        .on_context(DockAction::OpenMenu(task.id.clone()).into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .min_h(22.0)
                .padding(Edges::new(2.0, 7.0, 2.0, 28.0))
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .child(super::dot(color));
    if hovered {
        button = button.with_background(sidebar_row_hover(tokens));
    }
    button
        .with_test_id(id)
        .child(
            label(
                name,
                11.0,
                FontWeight::Regular,
                if hovered {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                },
            )
            .ellipsis(),
        )
        .child(spacer())
        .children(ctx.state.runs_on(task).map(|machine| {
            label(machine, 9.5, FontWeight::Regular, tokens.text_secondary).ellipsis()
        }))
        .child(
            label(
                subthread_state_label(task, has_card),
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        )
}

pub fn ended_row(dock: &Dock<'_, '_>, task: &OrchTask) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let failed = task.status == OrchTaskStatus::Failed;
    let prefix = if failed { "Failed" } else { "Cancelled" }.to_string();
    let mut rest = String::new();
    let project = task.project_id.as_ref().and_then(|id| {
        let project = ctx.state.projects.iter().find(|p| p.id == *id)?;
        Some(project.name.as_str())
    });
    let error = task.error.as_deref().filter(|_| failed);
    for part in [project, error].into_iter().flatten() {
        if !part.is_empty() {
            rest.push_str(&format!(" · {part}"));
        }
    }
    let open = row_is_open(ctx, &task.id);
    let hover_key = format!("dock-ended-hover:{}", task.id);
    let hover_target = if open { 1.0 } else { 0.0 };
    let hover_t = ctx.ui.motion.value(&hover_key, hover_target);
    let busy = ctx.state.is_thread_busy(&task.id);
    let subject = thread_label(task, &dock.prefixes);
    let (ticket, title) = title_parts(dock, task);
    let detail = if rest.is_empty() {
        DetailSpec::Plain(
            prefix,
            if failed {
                tokens.danger
            } else {
                tokens.text_muted
            },
            false,
        )
    } else {
        DetailSpec::Split {
            prefix,
            prefix_color: if failed {
                tokens.danger
            } else {
                tokens.text_muted
            },
            rest,
            rest_color: tokens.text_muted,
        }
    };
    let line = Line {
        task,
        badges: Vec::new(),
        ticket,
        title,
        detail: Some(detail),
        age: Some(format_thread_age(task, ctx.state.now_ms)),
        crew_tag: None,
        trailing_opacity: 1.0 - hover_t,
        indicator: Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(16.0)
                    .h(16.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(super::dot(if failed {
                tokens.danger
            } else {
                tokens.text_muted
            })),
        selected: false,
        crew_highlighted: false,
    };
    let mut row = shell(dock, task, main_part(dock, line), None)
        .with_motion(hover_key, hover_target, hover_target, 100, Ease::Out);
    if open || hover_t > 0.01 {
        let mut resume_btn = resume(ctx, task, busy, 2.0);
        let mut dismiss_btn = super::small_button(
            ctx,
            &format!("task-dismiss-{}", task.id),
            &format!("Dismiss {subject}"),
            IconKind::X,
            11.0,
            DockAction::DismissEnded(task.id.clone()).into(),
        )
        .with_disabled(busy)
        .with_tooltip("Dismiss — stays in History");
        if !open {
            resume_btn.test_id = None;
            resume_btn.action = None;
            resume_btn.focusable = false;
            dismiss_btn.test_id = None;
            dismiss_btn.action = None;
            dismiss_btn.focusable = false;
        }
        let mut overlay = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .pos_absolute(AbsoluteInset::new(Some(0.0), Some(3.0), Some(0.0), None))
                    .padding(Edges::new(0.0, 2.0, 0.0, 12.0))
                    .gap(2.0)
                    .align(Align::Center),
            )
            .with_background(tokens.bg_surface)
            .with_radius(tokens.radius_sm)
            .child(resume_btn)
            .child(dismiss_btn);
        if hover_t < 0.999 {
            overlay = overlay.with_effects(hover_t, 0.0, 0.0);
        }
        row = row.child(overlay);
    }
    row
}
