use super::Dock;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DockAction, FontWeight, IconKind, PixelSpriteKind, Role, UiAction,
};
use roger_kit::{label, spacer};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{OrchTask, OrchTaskStatus};
use roger_state::features::dock::{can_resume, is_cancellable, section_key};
use roger_state::logic::integrations::models::format_compact_task_model_label;
use roger_state::logic::threads::assignments::{
    is_auto_fix_task, thread_display_title, thread_label, thread_ticket_id,
};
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

pub fn section(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    tasks: &[&OrchTask],
    forced_open: bool,
) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let key = section_key(section);
    let collapsed = !forced_open && ctx.state.is_section_collapsed(key);
    let id = format!("dock-section-{key}");
    let title = section.label();
    let mut header = Element::row(Role::Button)
        .with_label(format!("{title} {}", tasks.len()))
        .with_value(if collapsed { "collapsed" } else { "expanded" })
        .with_action(DockAction::ToggleSection(key.to_string()).into())
        .with_disabled(forced_open)
        .with_focusable(!forced_open)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(4.0)
                .py(1.0)
                .gap(5.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .child(Element::icon(
            if collapsed {
                IconKind::ChevronRight
            } else {
                IconKind::ChevronDown
            },
            tokens.text_muted,
            9.0,
        ));
    if ctx.is_hovered(&id) || ctx.is_focused(&id) {
        header = header.with_background(tokens.bg_surface_hover);
    }
    if let Some(color) = step_color(ctx, section) {
        header = header.child(super::dot(color));
    }
    header = header
        .with_test_id(id)
        .child(label(
            title.to_uppercase(),
            9.5,
            FontWeight::SemiBold,
            tokens.text_muted,
        ))
        .child(spacer())
        .child(label(
            tasks.len().to_string(),
            9.5,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    let mut column = Element::column(Role::Region)
        .with_label(title)
        .with_style(LayoutStyle::column().w_full().gap(1.0).shrink(0.0))
        .child(header);
    if !collapsed {
        column = column.children(tasks.iter().map(|task| row(dock, section, task)));
    }
    column
}

fn needs_card(section: ThreadDockSection) -> bool {
    section.step().is_some()
}

fn indicator(dock: &Dock<'_, '_>, section: ThreadDockSection, task: &OrchTask) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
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
    if section == ThreadDockSection::Blocked && !live {
        return slot(super::dot(tokens.text_muted));
    }
    if needs_card(section) || task.status == OrchTaskStatus::Running {
        let bot = ctx.state.tasks.iter().position(|known| known.id == task.id);
        return slot(Element::pixel_art(
            PixelSpriteKind::CrewBot(bot.unwrap_or(0) as u8),
            16.0,
        ));
    }
    slot(super::dot(match task.status {
        _ if live || working => tokens.success,
        OrchTaskStatus::ReadyToShip => tokens.accent_text,
        OrchTaskStatus::Paused | OrchTaskStatus::Queued => tokens.warning,
        OrchTaskStatus::Failed => tokens.danger,
        _ => tokens.text_muted,
    }))
}

fn tag(text: &str, color: Color, tooltip: Option<&str>) -> Element {
    let mut tag = Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .h(14.0)
                .px(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(color.with_alpha(0.14))
        .with_radius(4.0)
        .child(label(text, 9.0, FontWeight::Medium, color));
    if let Some(tooltip) = tooltip {
        tag = tag.with_tooltip(tooltip);
    }
    tag
}

fn badges(dock: &Dock<'_, '_>, task: &OrchTask) -> Vec<Element> {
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
        badges.push(tag("Paused · Compute", tokens.warning, None));
    }
    if let Some(node) = task.node_name.as_deref().filter(|name| !name.is_empty()) {
        badges.push(tag(
            node,
            tokens.text_secondary,
            Some(&format!("Runs on {node}")),
        ));
    }
    badges
}

fn meta(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    task: &OrchTask,
    open_subs: &[&OrchTask],
) -> Option<String> {
    let state = dock.ctx.state;
    if section == ThreadDockSection::Blocked {
        return Some(state.blocked_row_detail(task));
    }
    if section == ThreadDockSection::Queued {
        if let Some(reason) = task.queue_reason.as_deref().filter(|r| !r.is_empty()) {
            return Some(reason.to_string());
        }
        if is_compute_paused_task(task) {
            return Some("Paused for compute — will resume automatically".to_string());
        }
    }
    if !open_subs.is_empty() {
        return Some(describe_group_progress(task, open_subs));
    }
    let models = state.features.settings.models.as_ref();
    let model = format_compact_task_model_label(&task.model, models)?;
    if section != ThreadDockSection::Working && !needs_card(section) {
        return Some(model.label);
    }
    // why: the merge pill already says when a merge is queued.
    let status = if task.merge_queued {
        describe_thread_status(&OrchTask {
            merge_queued: false,
            ..task.clone()
        })
        .label
    } else {
        describe_thread_status(task).label
    };
    Some(format!("{status} · {}", model.label))
}

struct Pill<'a> {
    id: String,
    text: &'a str,
    name: String,
    tooltip: &'a str,
    icon: Option<IconKind>,
    action: UiAction,
    strong: bool,
}

fn pill(ctx: &RenderCtx<'_>, pill: Pill<'_>, busy: bool) -> Element {
    let tokens = ctx.tokens;
    let color = if pill.strong {
        tokens.warning
    } else {
        tokens.text_primary
    };
    let active = ctx.is_hovered(&pill.id) || ctx.is_focused(&pill.id);
    let mut button = Element::row(Role::Button)
        .with_label(pill.name)
        .with_action(pill.action)
        .with_disabled(busy)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip(pill.tooltip)
        .with_style(
            LayoutStyle::row()
                .h(18.0)
                .px(6.0)
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(color.with_alpha(if active { 0.2 } else { 0.1 }))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(4.0);
    if let Some(icon) = pill.icon {
        button = button.child(Element::icon(icon, color, 8.0));
    }
    button
        .with_test_id(pill.id)
        .child(label(pill.text, 9.5, FontWeight::Medium, color))
}

fn start_now(ctx: &RenderCtx<'_>, task: &OrchTask, busy: bool) -> Element {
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
            strong: false,
        },
        busy,
    )
}

fn resume(ctx: &RenderCtx<'_>, task: &OrchTask, busy: bool) -> Element {
    pill(
        ctx,
        Pill {
            id: format!("task-resume-{}", task.id),
            text: "Resume",
            name: "Resume".to_string(),
            tooltip: "Resume thread",
            icon: Some(IconKind::Play),
            action: DockAction::Resume(task.id.clone()).into(),
            strong: false,
        },
        busy,
    )
}

fn merge_pill(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let merge = describe_merge_pill(task)?;
    Some(
        tag(merge.label, ctx.tokens.accent_text, Some(&merge.title))
            .with_test_id(format!("task-merge-{}", task.id)),
    )
}

fn actions(
    dock: &Dock<'_, '_>,
    section: ThreadDockSection,
    task: &OrchTask,
    open_row: bool,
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
        if open_row {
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
                    strong: true,
                },
                busy,
            ));
        }
    } else if queued {
        shown.push(start_now(ctx, task, busy));
    } else if open_row && can_cancel_merge(task) {
        shown.push(pill(
            ctx,
            Pill {
                id: format!("task-cancel-merge-{}", task.id),
                text: "Cancel merge",
                name: "Cancel merge".to_string(),
                tooltip: "Cancel automatic merge",
                icon: None,
                action: DockAction::CancelMerge(task.id.clone()).into(),
                strong: true,
            },
            busy,
        ));
    } else if let Some(merge) = merge_pill(ctx, task) {
        shown.push(merge);
    } else if resumable {
        shown.push(resume(ctx, task, busy));
    }
    if open_row {
        let (name, tooltip, action) = if is_cancellable(task.status) {
            (
                format!("Cancel thread {subject}"),
                "Cancel thread",
                DockAction::Cancel(task.id.clone()),
            )
        } else {
            (
                format!("Remove thread {subject}"),
                "Remove thread",
                DockAction::Remove(task.id.clone()),
            )
        };
        shown.push(
            super::small_button(
                ctx,
                &format!("task-end-{}", task.id),
                &name,
                IconKind::X,
                action.into(),
            )
            .with_disabled(busy)
            .with_tooltip(tooltip)
            .guard_presses(task.id.clone()),
        );
    }
    // why: last in both states, so the pointer that opened the row is still on it and not on ✕.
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
                strong: false,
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

struct Line<'a> {
    task: &'a OrchTask,
    badges: Vec<Element>,
    title: String,
    detail: Option<(String, Color)>,
    age: Option<String>,
    indicator: Element,
    tooltip: String,
    selected: bool,
}

fn title_of(dock: &Dock<'_, '_>, task: &OrchTask) -> String {
    let title = thread_display_title(task, &dock.prefixes);
    match thread_ticket_id(task, &dock.prefixes) {
        Some(id) => format!("{id}: {title}"),
        None => title.to_string(),
    }
}

fn main_part(dock: &Dock<'_, '_>, line: Line<'_>) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let id = format!("task-row-{}", line.task.id);
    let mut title_row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(4.0)
                .align(Align::Center)
                .clip(),
        )
        .children(line.badges);
    title_row = title_row.child(
        label(
            line.title.clone(),
            11.0,
            FontWeight::Medium,
            tokens.text_primary,
        )
        .ellipsis(),
    );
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
    let flagged = ctx.state.is_model_flagged(&line.task.id);
    let mut tooltip = line.tooltip;
    if flagged {
        tooltip.push_str(" (model routing flagged)");
    }
    if let Some((detail, color)) = line.detail {
        let mut detail_row =
            Element::row(Role::Region).with_style(LayoutStyle::row().gap(3.0).align(Align::Center));
        if flagged {
            detail_row = detail_row.child(
                Element::icon(IconKind::Flag, tokens.warning, 8.0)
                    .with_label("Model routing flagged"),
            );
        }
        let detail = label(detail, 9.5, FontWeight::Regular, color).ellipsis();
        text = text.child(detail_row.child(detail));
    }
    let mut main = Element::row(Role::ListItem)
        .with_test_id(id)
        .with_label(line.task.title.clone())
        .with_selected(line.selected)
        .with_action(DockAction::Open(line.task.id.clone()).into())
        .on_shift_click(DockAction::Attach(line.task.id.clone()).into())
        .with_tooltip(format!("{tooltip} · Right-click for options"))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .px(6.0)
                .py(4.0)
                .gap(7.0)
                .align(Align::Start),
        )
        .with_radius(tokens.radius_sm)
        .child(line.indicator)
        .child(text);
    if let Some(age) = line.age {
        main = main.child(label(age, 9.5, FontWeight::Regular, tokens.text_muted));
    }
    main
}

fn is_selected(ctx: &RenderCtx<'_>, dock: &Dock<'_, '_>, task_id: &str) -> bool {
    ctx.state.canvas_mode == roger_core::CanvasMode::Cards
        && dock
            .threads
            .card_index(task_id)
            .is_some_and(|index| index == ctx.state.selected_deck_index)
}

fn shell(dock: &Dock<'_, '_>, task: &OrchTask, main: Element) -> Element {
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
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .on_context(DockAction::OpenMenu(task.id.clone()).into())
        .child(main);
    if selected {
        row = row.with_background(tokens.bg_selected);
    } else if open || linked || menu_open {
        row = row.with_background(tokens.bg_surface_hover);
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
    let has_card = dock.threads.card_index(&task.id).is_some();
    let subject = thread_label(task, &dock.prefixes);
    let settled = matches!(
        section,
        ThreadDockSection::Completed | ThreadDockSection::Ended
    );
    let age = (settled && describe_merge_pill(task).is_none())
        .then(|| format_thread_age(task, ctx.state.now_ms));
    let line = Line {
        task,
        badges: badges(dock, task),
        title: title_of(dock, task),
        detail: meta(dock, section, task, &open_subs).map(|text| (text, tokens.text_muted)),
        age,
        indicator: indicator(dock, section, task),
        tooltip: ctx.state.thread_row_tooltip(task, &dock.prefixes, has_card),
        selected: is_selected(ctx, dock, &task.id),
    };
    let mut top = shell(dock, task, main_part(dock, line)).children(actions(
        dock,
        section,
        task,
        row_is_open(ctx, &task.id),
        &subject,
    ));
    let can_show_now = is_waiting_on_subthreads(task)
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
                strong: false,
            },
            ctx.state.is_thread_busy(&task.id),
        ));
    }
    if subs.is_empty() {
        return top;
    }
    let folded = ctx.state.features.dock.folded.contains(&task.id);
    let verb = if folded { "Show" } else { "Hide" };
    top = top.child(super::small_button(
        ctx,
        &format!("task-fold-{}", task.id),
        &format!("{verb} sub-threads of {subject}"),
        if folded {
            IconKind::ChevronRight
        } else {
            IconKind::ChevronDown
        },
        DockAction::ToggleSubthreads(task.id.clone()).into(),
    ));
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
                        .padding(roger_core::Edges::new(0.0, 0.0, 0.0, 22.0))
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
    let color = match subthread_state(task) {
        SubthreadState::Ready => tokens.success,
        SubthreadState::Updating => tokens.accent_text,
        SubthreadState::Asking => tokens.warning,
        _ if task.status == OrchTaskStatus::Failed => tokens.danger,
        _ => tokens.text_muted,
    };
    let id = format!("task-row-{}", task.id);
    let mut button = Element::row(Role::ListItem)
        .with_label(task.title.clone())
        .with_action(DockAction::Open(task.id.clone()).into())
        .on_shift_click(DockAction::Attach(task.id.clone()).into())
        .on_context(DockAction::OpenMenu(task.id.clone()).into())
        .with_tooltip(format!(
            "{} · Right-click for options",
            ctx.state.thread_row_tooltip(task, &dock.prefixes, has_card)
        ))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .px(6.0)
                .py(3.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_radius(tokens.radius_sm)
        .child(super::dot(color));
    if ctx.is_hovered(&id) || ctx.is_focused(&id) {
        button = button.with_background(tokens.bg_surface_hover);
    }
    button
        .with_test_id(id)
        .child(label(name, 10.5, FontWeight::Regular, tokens.text_primary).ellipsis())
        .child(spacer())
        .children(ctx.state.runs_on(task).map(|machine| {
            label(machine, 9.5, FontWeight::Regular, tokens.text_secondary)
        }))
        .child(label(
            subthread_state_label(task, has_card),
            9.5,
            FontWeight::Regular,
            tokens.text_muted,
        ))
}

pub fn ended_row(dock: &Dock<'_, '_>, task: &OrchTask) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let failed = task.status == OrchTaskStatus::Failed;
    let mut detail = if failed { "Failed" } else { "Cancelled" }.to_string();
    let project = task.project_id.as_ref().and_then(|id| {
        let project = ctx.state.projects.iter().find(|p| p.id == *id)?;
        Some(project.name.as_str())
    });
    let error = task.error.as_deref().filter(|_| failed);
    for part in [project, error].into_iter().flatten() {
        if !part.is_empty() {
            detail = format!("{detail} · {part}");
        }
    }
    let open = row_is_open(ctx, &task.id);
    let busy = ctx.state.is_thread_busy(&task.id);
    let subject = thread_label(task, &dock.prefixes);
    let line = Line {
        task,
        badges: Vec::new(),
        title: title_of(dock, task),
        detail: Some((
            detail,
            if failed {
                tokens.danger
            } else {
                tokens.text_muted
            },
        )),
        age: (!open).then(|| format_thread_age(task, ctx.state.now_ms)),
        indicator: super::dot(if failed {
            tokens.danger
        } else {
            tokens.text_muted
        }),
        tooltip: ctx.state.thread_row_tooltip(task, &dock.prefixes, false),
        selected: false,
    };
    let mut row = shell(dock, task, main_part(dock, line));
    if open {
        row = row.child(resume(ctx, task, busy)).child(
            super::small_button(
                ctx,
                &format!("task-dismiss-{}", task.id),
                &format!("Dismiss {subject}"),
                IconKind::X,
                DockAction::DismissEnded(task.id.clone()).into(),
            )
            .with_disabled(busy)
            .with_tooltip("Dismiss — stays in History"),
        );
    }
    row
}
