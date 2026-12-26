use super::{link_button, small_button, Dock};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, DockAction, FontWeight, IconKind, PerfDisplayStyle,
    PerfProcessUsage, Role, SettingsSection, UiAction, UiCommand,
};
use roger_kit::{button, label, paragraph, popover, spacer, switch_sm, ButtonVariant};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{ComputeSnapshot, WorkerNodeStatus, WorkerNodeView};
use roger_state::logic::integrations::provider_usage::{
    PacingStatus, ProviderUsageSummary, UsagePacing, UsageState, UsageTone,
};

const COMPUTE_POPOVER: &str = "dock-compute";
const COMPUTE_STRIP: &str = "dock-compute-strip";

fn tone_color(ctx: &RenderCtx<'_>, tone: UsageTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        UsageTone::Ok => tokens.success,
        UsageTone::Warning => tokens.warning,
        UsageTone::Danger => tokens.danger,
        UsageTone::Muted => tokens.text_muted,
    }
}

fn track(ctx: &RenderCtx<'_>, width: f32, pct: f32, color: Color, mark: Option<f32>) -> Element {
    let at = |value: f32| (width * value.clamp(0.0, 100.0) / 100.0).round();
    let mut bar = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(width).h(3.0).shrink(0.0))
        .with_background(ctx.tokens.bg_surface_active)
        .with_radius(1.5)
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(at(pct)).h(3.0))
                .with_background(color)
                .with_radius(1.5),
        );
    if let Some(mark) = mark {
        bar = bar.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .pos_absolute(AbsoluteInset::new(
                            Some(-1.0),
                            None,
                            None,
                            Some(at(mark).min(width - 1.0)),
                        ))
                        .w(1.0)
                        .h(5.0),
                )
                .with_background(ctx.tokens.text_secondary),
        );
    }
    bar
}

fn chip_value(item: &ProviderUsageSummary) -> String {
    match (item.state, item.headline_pct) {
        (UsageState::Ready, Some(pct)) => format!("{pct}%"),
        (UsageState::Loading, _) => "…".to_string(),
        (UsageState::Error, _) => "!".to_string(),
        _ => "—".to_string(),
    }
}

fn usage_chip(ctx: &RenderCtx<'_>, item: &ProviderUsageSummary, width: f32) -> Element {
    let tokens = ctx.tokens;
    let name = item.provider.label();
    let key = name.to_lowercase();
    let id = format!("dock-usage-chip-{key}");
    let popover_id = format!("dock-usage-{key}");
    let open = ctx.ui.popovers.anchor(&popover_id).is_some();
    let ready = item.state == UsageState::Ready && !item.windows.is_empty();
    let summary = if ready {
        item.windows
            .iter()
            .map(|split| format!("{} {}% left", split.label, split.pct))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        item.message.clone().unwrap_or_default()
    };
    let inner = width - 14.0;
    let mut top = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center))
        .child(label(name, 10.5, FontWeight::Medium, tokens.text_secondary))
        .child(spacer());
    if !ready {
        top = top.child(label(
            chip_value(item),
            10.5,
            FontWeight::SemiBold,
            tone_color(ctx, item.tone),
        ));
    }
    let mut chip = Element::column(Role::Button)
        .with_label(format!("{name} usage: {summary}"))
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: popover_id,
            anchor: AnchorTo::Node(id.clone()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip(summary)
        .with_style(LayoutStyle::column().w(width).p(7.0).gap(4.0).shrink(0.0))
        .with_background(tokens.bg_surface)
        .with_border(Border::new(
            1.0,
            if open || ctx.is_hovered(&id) {
                tokens.accent_border
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_sm)
        .with_test_id(id)
        .child(top);
    if ready {
        for split in &item.windows {
            chip = chip
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().w_full())
                        .child(label(
                            split.label.clone(),
                            9.0,
                            FontWeight::Regular,
                            tokens.text_muted,
                        ))
                        .child(spacer())
                        .child(label(
                            format!("{}%", split.pct),
                            9.5,
                            FontWeight::SemiBold,
                            tone_color(ctx, split.tone),
                        )),
                )
                .child(track(
                    ctx,
                    inner,
                    split.remaining_pct as f32,
                    tone_color(ctx, split.tone),
                    split.pacing.as_ref().map(expected_remaining),
                ));
        }
    } else {
        chip = chip.child(track(
            ctx,
            inner,
            item.headline_pct.unwrap_or(0) as f32,
            tone_color(ctx, item.tone),
            None,
        ));
    }
    chip
}

fn expected_remaining(pacing: &UsagePacing) -> f32 {
    pacing.expected_remaining_pct as f32
}

fn usage_popover(ctx: &RenderCtx<'_>, item: &ProviderUsageSummary) -> Option<Element> {
    let tokens = ctx.tokens;
    let name = item.provider.label();
    let key = name.to_lowercase();
    let id = format!("dock-usage-{key}");
    popover(
        ctx.ui,
        &id,
        Placement {
            side: Side::Top,
            ..Default::default()
        },
        tokens,
        || {
            let loading = item.state == UsageState::Loading
                || ctx.state.is_loading(if key == "claude" {
                    roger_protocol::ApiCommand::from(roger_protocol::SettingsCommand::ClaudeUsage {
                        refresh: true,
                    })
                } else {
                    roger_protocol::SettingsCommand::AntigravityUsage { refresh: true }.into()
                });
            let refresh_id = format!("dock-usage-refresh-{key}");
            let settings_id = format!("dock-usage-settings-{key}");
            let open_settings = UiAction::OpenSettings(SettingsSection::Providers);
            let mut panel = Element::column(Role::Dialog)
                .with_label(format!("{name} usage"))
                .with_style(LayoutStyle::column().w(268.0).p(12.0).gap(8.0))
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().w_full().align(Align::Center))
                        .child(label(
                            format!("{name} usage"),
                            12.0,
                            FontWeight::SemiBold,
                            tokens.text_primary,
                        ))
                        .child(spacer())
                        .child(
                            link_button(
                                ctx,
                                &refresh_id,
                                if loading { "Updating…" } else { "Refresh" }.to_string(),
                                DockAction::RefreshUsage(key.clone()).into(),
                            )
                            .with_label(format!("Refresh {name} usage"))
                            .with_disabled(loading),
                        ),
                );
            for group in &item.groups {
                if item.groups.len() > 1 {
                    panel = panel.child(label(
                        group.name.clone(),
                        10.0,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    ));
                }
                for bucket in &group.buckets {
                    let color = tone_color(ctx, bucket.tone);
                    panel = panel
                        .child(
                            Element::row(Role::Region)
                                .with_style(LayoutStyle::row().w_full())
                                .child(label(
                                    bucket.name.clone(),
                                    11.0,
                                    FontWeight::Regular,
                                    tokens.text_primary,
                                ))
                                .child(spacer())
                                .child(label(
                                    format!("{}% left", bucket.remaining_pct.round()),
                                    11.0,
                                    FontWeight::SemiBold,
                                    color,
                                )),
                        )
                        .child(track(
                            ctx,
                            244.0,
                            bucket.remaining_pct as f32,
                            color,
                            bucket.pacing.as_ref().map(expected_remaining),
                        ));
                    let pace = bucket.pacing.as_ref();
                    if bucket.reset_label.is_some() || pace.is_some() {
                        let over = pace.is_some_and(|p| p.status == PacingStatus::Over);
                        panel = panel.child(
                            Element::row(Role::Region)
                                .with_style(LayoutStyle::row().w_full())
                                .child(label(
                                    bucket.reset_label.clone().unwrap_or_default(),
                                    9.5,
                                    FontWeight::Regular,
                                    tokens.text_muted,
                                ))
                                .child(spacer())
                                .child(label(
                                    pace.map(|p| p.short_label.clone()).unwrap_or_default(),
                                    9.5,
                                    FontWeight::Regular,
                                    if over {
                                        tokens.warning
                                    } else {
                                        tokens.text_muted
                                    },
                                )),
                        );
                    }
                }
            }
            if item.groups.is_empty() {
                panel = panel
                    .child(paragraph(
                        item.message.clone().unwrap_or_default(),
                        11.0,
                        tokens.text_secondary,
                        1.4,
                    ))
                    .child(button(
                        &settings_id,
                        "Open Settings",
                        ButtonVariant::Secondary,
                        None,
                        open_settings.clone(),
                        ctx.is_hovered(&settings_id),
                        ctx.is_focused(&settings_id),
                        tokens,
                    ));
            }
            let fetched = item
                .fetched_at_label
                .clone()
                .unwrap_or_else(|| if loading { "Checking…" } else { "Not synced" }.to_string());
            let mut foot = Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center))
                .child(label(fetched, 9.5, FontWeight::Regular, tokens.text_muted))
                .child(spacer());
            if !item.groups.is_empty() {
                foot = foot.child(link_button(
                    ctx,
                    &settings_id,
                    "Settings".to_string(),
                    open_settings,
                ));
            }
            panel.child(foot)
        },
    )
}

pub(super) fn usage(dock: &Dock<'_, '_>) -> Vec<Element> {
    let ctx = dock.ctx;
    let items = ctx.state.provider_usage();
    if items.is_empty() {
        return Vec::new();
    }
    let elevated = ctx.state.threads_dock_view != roger_core::ThreadsDockView::Recent;
    let inner = dock.width - if elevated { 22.0 } else { 0.0 };
    let width = ((inner - 6.0 * (items.len() as f32 - 1.0)) / items.len() as f32).floor();
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .gap(6.0)
            .align(Align::Start)
            .shrink(0.0),
    );
    row = row.children(items.iter().map(|item| usage_chip(ctx, item, width)));
    let mut section = Element::column(Role::Region)
        .with_label("Usage")
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
        .child(label(
            "Usage",
            11.0,
            FontWeight::Medium,
            ctx.tokens.text_secondary,
        ))
        .child(row);
    section = section.children(items.iter().filter_map(|item| usage_popover(ctx, item)));
    vec![section]
}

struct Metric {
    label: &'static str,
    pct: Option<u8>,
    cap: u8,
    detail: Option<String>,
}

fn clamp_pct(value: f32) -> u8 {
    value.round().clamp(0.0, 100.0) as u8
}

fn metrics(compute: Option<&ComputeSnapshot>) -> [Metric; 3] {
    let cap = |value: Option<u8>, default: u8| value.filter(|v| *v > 0).unwrap_or(default);
    let gb = |value: f32| {
        if value >= 10.0 {
            format!("{value:.0}")
        } else {
            format!("{value:.1}")
        }
    };
    let gpu = compute.and_then(|c| c.gpu_pct).map(clamp_pct);
    [
        Metric {
            label: "CPU",
            pct: compute.map(|c| clamp_pct(c.cpu_pct)),
            cap: cap(compute.map(|c| c.max_cpu_pct), 90),
            detail: None,
        },
        Metric {
            label: "GPU",
            pct: gpu,
            cap: cap(compute.map(|c| c.max_gpu_pct), 85),
            detail: compute
                .and_then(|c| c.gpu_memory_used_mb)
                .map(|mb| format!("{mb} MB VRAM"))
                .or_else(|| gpu.is_none().then(|| "Unavailable".to_string())),
        },
        Metric {
            label: "RAM",
            pct: compute.map(|c| clamp_pct(c.ram_pct)),
            cap: cap(compute.map(|c| c.max_ram_pct), 85),
            detail: compute
                .filter(|c| c.ram_total_gb > 0.0)
                .map(|c| format!("{}/{} GB", gb(c.ram_used_gb), gb(c.ram_total_gb))),
        },
    ]
}

fn metric_color(ctx: &RenderCtx<'_>, metric: &Metric, caps: bool) -> Color {
    let tokens = ctx.tokens;
    let Some(pct) = metric.pct else {
        return tokens.text_muted;
    };
    let (danger, warning) = if caps {
        (metric.cap, metric.cap.saturating_sub(10))
    } else {
        (90, 75)
    };
    if pct >= danger {
        tokens.danger
    } else if pct >= warning {
        tokens.warning
    } else {
        tokens.success
    }
}

fn pct_text(pct: Option<u8>) -> String {
    pct.map_or_else(|| "—".to_string(), |pct| format!("{pct}%"))
}

fn is_paused(compute: Option<&ComputeSnapshot>) -> bool {
    compute.is_some_and(|c| c.queue_paused || c.throttled || c.auto_paused_tasks > 0)
}

fn badge_text(compute: Option<&ComputeSnapshot>, metrics: &[Metric; 3]) -> String {
    let Some(c) = compute else {
        return "Sampling…".to_string();
    };
    if c.queue_paused {
        return "Paused".to_string();
    }
    if c.throttled {
        if let Some(reason) = c.throttle_reason.as_deref().filter(|r| !r.is_empty()) {
            return format!("Paused · {reason}");
        }
        let hot = metrics
            .iter()
            .find(|m| m.pct.is_some_and(|pct| pct >= m.cap));
        return match hot {
            Some(m) => format!("Paused · {} {}", m.label, pct_text(m.pct)),
            None => "Paused".to_string(),
        };
    }
    if c.auto_paused_tasks > 0 {
        return format!("Paused ({})", c.auto_paused_tasks);
    }
    format!("{}/{} slots", c.active_tasks, c.max_concurrent_tasks)
}

fn worker_summary(workers: &[WorkerNodeView]) -> Option<(usize, String)> {
    if workers.is_empty() {
        return None;
    }
    let online = workers
        .iter()
        .filter(|w| {
            matches!(
                w.status,
                WorkerNodeStatus::Online | WorkerNodeStatus::Degraded
            )
        })
        .count();
    let (active, max) = workers.iter().fold((0, 0), |(active, max), w| {
        (
            active + w.telemetry.active_slots,
            max + w.telemetry.max_slots,
        )
    });
    Some((online, format!("{online} online · {active}/{max} remote")))
}

fn toggle_compute() -> UiAction {
    UiAction::Ui(UiCommand::TogglePopover {
        id: COMPUTE_POPOVER.to_string(),
        anchor: AnchorTo::Node(COMPUTE_STRIP.to_string()),
    })
}

pub(super) fn compute(dock: &Dock<'_, '_>) -> Element {
    let ctx = dock.ctx;
    let tokens = ctx.tokens;
    let reading = ctx.state.compute_reading();
    let compute = reading.as_ref();
    let caps = compute.is_none_or(|c| c.caps_enabled);
    let metrics = metrics(compute);
    let badge = badge_text(compute, &metrics);
    let paused = is_paused(compute);
    let summary = format!(
        "Performance: {}, {badge}",
        metrics
            .iter()
            .map(|m| format!("{} {}", m.label, pct_text(m.pct)))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let compact = ctx.state.perf_display_style == PerfDisplayStyle::Compact;
    let elevated = ctx.state.threads_dock_view != roger_core::ThreadsDockView::Recent;
    let inner = dock.width - if elevated { 22.0 } else { 0.0 };
    let open = ctx.ui.popovers.anchor(COMPUTE_POPOVER).is_some();
    let border = if open || ctx.is_hovered(COMPUTE_STRIP) {
        tokens.accent_border
    } else {
        tokens.border_subtle
    };
    let mut trigger = Element::row(Role::Button)
        .with_test_id(COMPUTE_STRIP)
        .with_label(summary.clone())
        .with_action(toggle_compute())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip(summary)
        .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center));
    if compact {
        trigger = trigger
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(26.0)
                    .px(8.0)
                    .gap(8.0)
                    .align(Align::Center),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm);
        for metric in &metrics {
            let color = metric_color(ctx, metric, caps);
            trigger = trigger.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(4.0).align(Align::Center))
                    .child(super::dot(color))
                    .child(label(
                        metric.label,
                        10.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    ))
                    .child(label(
                        pct_text(metric.pct),
                        10.5,
                        FontWeight::SemiBold,
                        tokens.text_primary,
                    )),
            );
        }
        let pill = match compute {
            None => "—".to_string(),
            Some(c) if c.queue_paused || c.throttled => "Paused".to_string(),
            Some(c) if c.auto_paused_tasks > 0 => format!("Paused ({})", c.auto_paused_tasks),
            Some(c) => format!("{}/{}", c.active_tasks, c.max_concurrent_tasks),
        };
        trigger = trigger.child(spacer()).child(label(
            pill,
            10.0,
            FontWeight::Medium,
            if paused {
                tokens.warning
            } else {
                tokens.text_muted
            },
        ));
    } else {
        let width = ((inner - 12.0) / 3.0).floor();
        for metric in &metrics {
            let color = metric_color(ctx, metric, caps);
            trigger = trigger.child(
                Element::column(Role::Region)
                    .with_style(LayoutStyle::column().w(width).p(6.0).gap(4.0).shrink(0.0))
                    .with_background(tokens.bg_surface)
                    .with_border(Border::new(1.0, border))
                    .with_radius(tokens.radius_sm)
                    .child(
                        Element::row(Role::Region)
                            .with_style(LayoutStyle::row().w_full().align(Align::Center))
                            .child(label(
                                metric.label,
                                9.5,
                                FontWeight::Regular,
                                tokens.text_muted,
                            ))
                            .child(spacer())
                            .child(label(
                                pct_text(metric.pct),
                                11.0,
                                FontWeight::SemiBold,
                                color,
                            )),
                    )
                    .child(track(
                        ctx,
                        width - 12.0,
                        f32::from(metric.pct.unwrap_or(0)),
                        color,
                        Some(f32::from(metric.cap)),
                    )),
            );
        }
    }
    let mut section = Element::column(Role::Region)
        .with_label("Performance")
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0));
    if !compact {
        section = section.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center))
                .child(label(
                    "Performance",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ))
                .child(spacer())
                .child(label(
                    badge,
                    10.0,
                    FontWeight::Regular,
                    if paused {
                        tokens.warning
                    } else {
                        tokens.text_muted
                    },
                )),
        );
    }
    section = section.child(trigger);
    if let Some((_, text)) = worker_summary(&ctx.state.workers) {
        section = section.child(
            link_button(ctx, "dock-workers-pill", text.clone(), toggle_compute())
                .with_label(format!("Worker nodes: {text}")),
        );
    }
    section.children(popover(
        ctx.ui,
        COMPUTE_POPOVER,
        Placement {
            side: Side::Top,
            ..Default::default()
        },
        tokens,
        || compute_panel(ctx, compute, &metrics),
    ))
}

fn switch_row(ctx: &RenderCtx<'_>, id: &str, name: &str, on: bool, action: UiAction) -> Element {
    let tokens = ctx.tokens;
    Element::row(Role::Switch)
        .with_test_id(id)
        .with_label(name)
        .with_checked(Some(on))
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween),
        )
        .child(label(name, 11.0, FontWeight::Regular, tokens.text_primary))
        .child(switch_sm(on, tokens))
}

fn compute_panel(
    ctx: &RenderCtx<'_>,
    compute: Option<&ComputeSnapshot>,
    metrics: &[Metric; 3],
) -> Element {
    let tokens = ctx.tokens;
    let caps = compute.is_none_or(|c| c.caps_enabled);
    let auto_paused = compute.map_or(0, |c| c.auto_paused_tasks);
    let slots = compute.map_or_else(
        || "Sampling…".to_string(),
        |c| {
            let mut text = format!("{}/{} active", c.active_tasks, c.max_concurrent_tasks);
            let queued = c.queued_tasks.saturating_sub(auto_paused);
            if queued > 0 {
                text.push_str(&format!(" · {queued} queued"));
            }
            if auto_paused > 0 {
                text.push_str(&format!(" · {auto_paused} paused"));
            }
            text
        },
    );
    let mut panel = Element::column(Role::Dialog)
        .with_label("Performance and compute caps")
        .with_style(LayoutStyle::column().w(276.0).p(12.0).gap(8.0))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full())
                .child(label(
                    "Performance",
                    12.0,
                    FontWeight::SemiBold,
                    tokens.text_primary,
                ))
                .child(spacer())
                .child(label(slots, 10.5, FontWeight::Regular, tokens.text_muted)),
        );
    if let Some(c) = compute.filter(|_| is_paused(compute)) {
        let mut parts = Vec::new();
        if c.queue_paused {
            parts.push("Compute queue paused manually.".to_string());
        } else if c.throttled {
            parts.push(
                match c.throttle_reason.as_deref().filter(|r| !r.is_empty()) {
                    Some(reason) => format!("Throttled: {reason}."),
                    None => "Throttled by compute cap.".to_string(),
                },
            );
        }
        if auto_paused > 0 {
            let noun = if auto_paused == 1 {
                "thread"
            } else {
                "threads"
            };
            parts.push(format!(
                "{auto_paused} {noun} paused for compute — resumes automatically when load cools."
            ));
        }
        panel = panel.child(paragraph(parts.join(" "), 11.0, tokens.warning, 1.4));
    }
    for metric in metrics {
        let color = metric_color(ctx, metric, caps);
        let mut head = Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().gap(6.0))
            .child(label(
                metric.label,
                11.0,
                FontWeight::Medium,
                tokens.text_primary,
            ));
        if let Some(detail) = &metric.detail {
            head = head.child(label(
                detail.clone(),
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        let sub = if compute.is_some_and(|c| c.caps_enabled) {
            format!(
                "Cap {}% · Resume < {}%",
                metric.cap,
                metric.cap.saturating_sub(10)
            )
        } else {
            format!("Caps disabled (marker at {}%)", metric.cap)
        };
        panel = panel
            .child(
                head.child(spacer())
                    .child(label(
                        pct_text(metric.pct),
                        11.0,
                        FontWeight::SemiBold,
                        color,
                    ))
                    .child(label(
                        format!("/ {}%", metric.cap),
                        10.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )),
            )
            .child(track(
                ctx,
                252.0,
                f32::from(metric.pct.unwrap_or(0)),
                color,
                Some(f32::from(metric.cap)),
            ))
            .child(label(sub, 9.5, FontWeight::Regular, tokens.text_muted));
    }
    if !ctx.state.workers.is_empty() {
        panel = panel.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().align(Align::Center))
                .child(label(
                    "Workers",
                    11.0,
                    FontWeight::SemiBold,
                    tokens.text_primary,
                ))
                .child(spacer())
                .child(link_button(
                    ctx,
                    "dock-manage-workers",
                    "Manage".to_string(),
                    UiAction::OpenSettings(SettingsSection::Workers),
                )),
        );
        for worker in &ctx.state.workers {
            let color = match worker.status {
                WorkerNodeStatus::Online => tokens.success,
                WorkerNodeStatus::Degraded | WorkerNodeStatus::Draining => tokens.warning,
                WorkerNodeStatus::Offline => tokens.danger,
                WorkerNodeStatus::Unknown => tokens.text_muted,
            };
            let telemetry = &worker.telemetry;
            panel = panel.child(
                Element::row(Role::Region)
                    .with_label(worker.name.clone())
                    .with_style(LayoutStyle::row().w_full().gap(6.0).align(Align::Center))
                    .child(super::dot(color))
                    .child(label(
                        worker.name.clone(),
                        11.0,
                        FontWeight::Regular,
                        tokens.text_primary,
                    ))
                    .child(spacer())
                    .child(label(
                        format!(
                            "{}/{} · {}%/{}%",
                            telemetry.active_slots,
                            telemetry.max_slots,
                            clamp_pct(telemetry.cpu_pct),
                            clamp_pct(telemetry.ram_pct)
                        ),
                        10.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    )),
            );
        }
    }
    let compact = ctx.state.perf_display_style == PerfDisplayStyle::Compact;
    let style_button = |id: &str, name: &str, on: bool, value: &str| {
        link_button(
            ctx,
            id,
            name.to_string(),
            DockAction::SetStripStyle(value.to_string()).into(),
        )
        .with_selected(on)
        .with_background(if on {
            tokens.bg_selected
        } else {
            Color::TRANSPARENT
        })
    };
    let paused_by_user = ctx.state.perf_pause_queue;
    let state = ctx.state;
    let toggle = |key: &str| UiAction::ToggleSettingBool(key.to_string());
    panel = panel
        .child(
            Element::row(Role::Region)
                .with_label("Display style")
                .with_style(LayoutStyle::row().w_full().gap(4.0).align(Align::Center))
                .child(label(
                    "Display style",
                    11.0,
                    FontWeight::Regular,
                    tokens.text_primary,
                ))
                .child(spacer())
                .child(style_button(
                    "dock-style-chips",
                    "3-Chip",
                    !compact,
                    "chips",
                ))
                .child(style_button(
                    "dock-style-compact",
                    "Compact",
                    compact,
                    "compact",
                )),
        )
        .child(switch_row(
            ctx,
            "dock-pause-queue",
            "Pause compute queue",
            paused_by_user,
            toggle("perf_pause_queue"),
        ))
        .child(
            switch_row(
                ctx,
                "dock-auto-pause",
                "Auto-pause running threads",
                state.perf_auto_pause,
                toggle("perf_auto_pause"),
            )
            .with_disabled(!caps),
        )
        .child(
            switch_row(
                ctx,
                "dock-autopilot",
                "Auto-pilot",
                state.perf_auto_pilot,
                toggle("perf_auto_pilot"),
            )
            .with_tooltip(crate::features::linear::AUTOPILOT_HINT),
        );
    let footnote = match compute {
        None => "Waiting for telemetry",
        Some(c) if c.caps_enabled => "Caps active",
        Some(_) => "Caps off",
    };
    panel.child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().align(Align::Center))
            .child(label(
                footnote,
                10.0,
                FontWeight::Regular,
                tokens.text_muted,
            ))
            .child(spacer())
            .child(link_button(
                ctx,
                "dock-compute-settings",
                "Settings".to_string(),
                UiAction::OpenSettings(SettingsSection::Providers),
            )),
    )
}

pub fn readout(ctx: &RenderCtx<'_>) -> Option<Element> {
    if !ctx.state.features.dock.readout_open {
        return None;
    }
    let tokens = ctx.tokens;
    let sample = ctx.state.native.perf_sample.as_ref();
    let previous = ctx.state.features.dock.previous_sample.as_ref();
    let describe = |now: Option<&PerfProcessUsage>, before: Option<&PerfProcessUsage>| {
        let Some(now) = now else {
            return "Waiting for a sample".to_string();
        };
        let elapsed_ms = sample.zip(previous).map_or(0, |(sample, previous)| {
            sample.at_ms.saturating_sub(previous.at_ms)
        });
        let cpu = before
            .filter(|before| before.pid == now.pid && elapsed_ms > 0)
            .map_or_else(
                || "…".to_string(),
                |before| {
                    let busy = now.cpu_seconds - before.cpu_seconds;
                    let pct = (busy / (elapsed_ms as f64 / 1_000.0) * 100.0).max(0.0);
                    format!("{pct:.1}%")
                },
            );
        format!("{cpu} CPU · {} MB", now.memory_mb.round())
    };
    let mut rows = vec![
        (
            "Window",
            describe(
                sample.and_then(|s| s.renderer.as_ref()),
                previous.and_then(|s| s.renderer.as_ref()),
            ),
        ),
        (
            "GPU process",
            describe(
                sample.and_then(|s| s.gpu.as_ref()),
                previous.and_then(|s| s.gpu.as_ref()),
            ),
        ),
    ];
    if let Some(sample) = sample {
        rows.push((
            "Acceleration",
            if sample.software.is_empty() {
                "On".to_string()
            } else {
                format!("Off for {}", sample.software.join(", "))
            },
        ));
    }
    let header = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().align(Align::Center))
        .child(label(
            "Performance",
            11.0,
            FontWeight::SemiBold,
            tokens.text_primary,
        ))
        .child(spacer())
        .child(
            small_button(
                ctx,
                "perf-readout-close",
                "Hide performance",
                IconKind::X,
                DockAction::TogglePerfReadout.into(),
            )
            .with_tooltip("Hide performance"),
        );
    let panel = Element::column(Role::Region)
        .with_test_id("perf-readout")
        .with_label("Performance readout")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tr(56.0, 16.0))
                .w(240.0)
                .p(8.0)
                .gap(4.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(header);
    Some(panel.children(rows.into_iter().map(|(name, value)| {
        Element::row(Role::Region)
            .with_label(format!("{name}: {value}"))
            .with_style(LayoutStyle::row().w_full())
            .child(label(name, 10.0, FontWeight::Regular, tokens.text_muted))
            .child(spacer())
            .child(label(value, 10.0, FontWeight::Regular, tokens.text_primary))
    })))
}
