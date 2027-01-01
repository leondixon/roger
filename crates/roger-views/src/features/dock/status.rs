use super::{link_button, small_button, Dock};
use crate::features::settings::widgets::{BtnSize, View};
use crate::features::settings::{
    is_busy, is_manual_only, manual_only_reason, run, threads_on, Search,
};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, DockAction, Ease, Edges, FontKind, FontWeight, IconKind,
    PerfDisplayStyle, PerfProcessUsage, Role, SettingsAction, SettingsSection, Shadow, TextAlign,
    TextStyle, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{
    button, divider, label, paragraph, popover, scroll_area, spacer, split_wrapping_row,
    wrapping_row, ButtonVariant,
};
use roger_layout::{AbsoluteInset, Align, Dim, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{
    ComputeSnapshot, HubWorkerView, LoadStage, MachineRole, NodeRoutingMode, OrchTaskStatus,
    WorkerCommand, WorkerNodeStatus, WorkerNodeView, WorkerUpdateState,
};
use roger_state::features::settings::effective_worker_max_slots;
use roger_state::logic::integrations::provider_usage::{
    PacingStatus, ProviderUsageSummary, UsagePacing, UsageProvider, UsageState, UsageTone,
};

const COMPUTE_POPOVER: &str = "dock-compute";
const SUMMARY_HEIGHT: f32 = 32.0;
const COMPUTE_STRIP: &str = "dock-compute-strip";
const FORCE_UPDATE_KEY: &str = "dock-force-update:";

fn brand_icon_and_color(ctx: &RenderCtx<'_>, provider: UsageProvider) -> (IconKind, Color) {
    let dark = ctx.tokens.theme == ThemeMode::Dark;
    match provider {
        UsageProvider::Claude => (
            IconKind::BrandClaude,
            if dark {
                Color::rgb(217.0 / 255.0, 119.0 / 255.0, 87.0 / 255.0)
            } else {
                Color::rgb(200.0 / 255.0, 100.0 / 255.0, 67.0 / 255.0)
            },
        ),
        UsageProvider::Antigravity => (
            IconKind::BrandGemini,
            if dark {
                Color::rgb(124.0 / 255.0, 140.0 / 255.0, 248.0 / 255.0)
            } else {
                Color::rgb(91.0 / 255.0, 92.0 / 255.0, 230.0 / 255.0)
            },
        ),
    }
}

fn tone_fill_color(ctx: &RenderCtx<'_>, provider: UsageProvider, tone: UsageTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        UsageTone::Ok => brand_icon_and_color(ctx, provider).1,
        UsageTone::Warning => tokens.warning,
        UsageTone::Danger => tokens.danger,
        UsageTone::Muted => Color::TRANSPARENT,
    }
}

fn tone_text_color(ctx: &RenderCtx<'_>, tone: UsageTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        UsageTone::Ok => tokens.text_primary,
        UsageTone::Warning => tokens.warning,
        UsageTone::Danger => tokens.danger,
        UsageTone::Muted => tokens.text_muted,
    }
}

fn text_lh(
    text: impl Into<String>,
    size: f32,
    weight: FontWeight,
    line_height: f32,
    color: Color,
) -> Element {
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

fn track(
    ctx: &RenderCtx<'_>,
    motion_key: &str,
    width: f32,
    height: f32,
    pct: f32,
    color: Color,
    mark: Option<(f32, bool)>,
) -> Element {
    let pct = pct.clamp(0.0, 100.0);
    let anim_pct = ctx.ui.motion.value(motion_key, pct);
    let radius = height * 0.5;
    let mut bar = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w_full().h(height).shrink(0.0))
        .with_background(ctx.tokens.text_primary.with_alpha(0.10))
        .with_radius(radius)
        .child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .width(Dim::Percent(anim_pct))
                        .h(height),
                )
                .with_background(color)
                .with_radius(radius)
                .with_motion(motion_key, pct, pct, 180, Ease::Out),
        );
    if let Some((mark_pct, active)) = mark {
        let left = (width * mark_pct.clamp(0.0, 100.0) / 100.0 - 0.75)
            .clamp(0.0, (width - 1.5).max(0.0));
        bar = bar.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .pos_absolute(AbsoluteInset::new(
                            Some(-1.0),
                            None,
                            None,
                            Some(left),
                        ))
                        .w(1.5)
                        .h(height + 2.0),
                )
                .with_background(
                    ctx.tokens
                        .text_secondary
                        .with_alpha(if active { 1.0 } else { 0.4 }),
                )
                .with_radius(1.0),
        );
    }
    bar
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
fn usage_track(
    ctx: &RenderCtx<'_>,
    motion_key: &str,
    width: f32,
    height: f32,
    pct: f32,
    provider: UsageProvider,
    tone: UsageTone,
    pacing: Option<&UsagePacing>,
) -> Element {
    let pct = pct.clamp(0.0, 100.0);
    let fill_key = format!("usage-fill:{motion_key}");
    let anim_pct = ctx.ui.motion.value(&fill_key, pct);
    let radius = height * 0.5;
    let color = tone_fill_color(ctx, provider, tone);
    let mut bar = Element::container(Role::Region)
        .with_style(LayoutStyle::default().w_full().h(height).shrink(0.0))
        .with_background(ctx.tokens.text_primary.with_alpha(0.10))
        .with_radius(radius)
        .child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .width(Dim::Percent(anim_pct))
                        .h(height),
                )
                .with_background(color)
                .with_radius(radius)
                .with_motion(fill_key, pct, pct, 180, Ease::Out),
        );
    if let Some(pace) = pacing {
        let mark_pct = (pace.expected_remaining_pct as f32).clamp(0.0, 100.0);
        let mark_key = format!("usage-pace:{motion_key}");
        let anim_mark_pct = ctx.ui.motion.value(&mark_key, mark_pct);
        let over = pace.status == PacingStatus::Over;
        if over && anim_mark_pct > anim_pct {
            let left_px = (width * anim_pct / 100.0).clamp(0.0, width);
            let gap_w = (width * (anim_mark_pct - anim_pct) / 100.0).clamp(0.0, width - left_px);
            let gap_color = if tone == UsageTone::Danger {
                ctx.tokens.danger.with_alpha(0.30)
            } else {
                ctx.tokens.warning.with_alpha(0.28)
            };
            bar = bar.child(
                Element::container(Role::Region)
                    .with_style(
                        LayoutStyle::default()
                            .pos_absolute(AbsoluteInset::new(
                                Some(0.0),
                                None,
                                None,
                                Some(left_px),
                            ))
                            .w(gap_w)
                            .h(height),
                    )
                    .with_background(gap_color)
                    .with_radius(radius),
            );
        }
        let left = (width * anim_mark_pct / 100.0 - 0.75).clamp(0.0, (width - 1.5).max(0.0));
        bar = bar.child(
            Element::container(Role::Region)
                .with_style(
                    LayoutStyle::default()
                        .pos_absolute(AbsoluteInset::new(
                            Some(-2.0),
                            None,
                            None,
                            Some(left),
                        ))
                        .w(1.5)
                        .h(height + 4.0),
                )
                .with_background(
                    ctx.tokens
                        .text_strong
                        .with_alpha(if over { 1.0 } else { 0.90 }),
                )
                .with_radius(1.0)
                .with_motion(mark_key, mark_pct, mark_pct, 180, Ease::Out),
        );
    }
    bar
}

fn chip_value(item: &ProviderUsageSummary) -> String {
    match (item.state, item.headline_pct) {
        (UsageState::Ready, Some(pct)) => format!("{pct}%"),
        (UsageState::Loading, _) => "…".to_string(),
        _ => "—".to_string(),
    }
}

fn usage_chip(ctx: &RenderCtx<'_>, item: &ProviderUsageSummary, width: f32) -> Element {
    let tokens = ctx.tokens;
    let name = item.provider.label();
    let (brand_icon, brand_color) = brand_icon_and_color(ctx, item.provider);
    let key = name.to_lowercase();
    let id = format!("dock-usage-chip-{key}");
    let popover_id = format!("dock-usage-{key}");
    let open = ctx.ui.popovers.anchor(&popover_id).is_some();
    let ready = item.state == UsageState::Ready && !item.windows.is_empty();
    let summary = if ready {
        item.windows
            .iter()
            .map(|split| {
                let mut part = format!("{} {}% left", split.label, split.pct);
                if let Some(pace) = &split.pacing {
                    part.push_str(" (");
                    part.push_str(&pace.summary);
                    part.push(')');
                }
                part
            })
            .collect::<Vec<_>>()
            .join(" · ")
    } else {
        match item.state {
            UsageState::Loading => "checking".to_string(),
            UsageState::Error => "unavailable".to_string(),
            _ => "not synced yet".to_string(),
        }
    };
    let full_summary = format!("{name} usage: {summary}");
    let inner = width - 16.0;
    let hovered = open || ctx.is_hovered(&id);
    let mut top = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .align(Align::Center)
                .gap(4.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().min_w(0.0).align(Align::Center).gap(5.0))
                .child(Element::icon(brand_icon, brand_color, 11.0))
                .child(label(name, 10.5, FontWeight::Medium, tokens.text_secondary).ellipsis()),
        )
        .child(spacer());
    if !ready {
        top = top.child(
            label(
                chip_value(item),
                10.5,
                FontWeight::SemiBold,
                tone_text_color(ctx, item.tone),
            )
            .with_style(LayoutStyle::default().shrink(0.0)),
        );
    }
    let mut chip = Element::column(Role::Button)
        .with_label(full_summary.clone())
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: popover_id,
            anchor: AnchorTo::Node(id.clone()),
        }))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip(full_summary)
        .with_style(
            LayoutStyle::column()
                .w(width)
                .padding(Edges::new(6.0, 8.0, 7.0, 8.0))
                .gap(5.0)
                .shrink(0.0),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface.with_alpha(0.78)
        })
        .with_border(Border::new(
            1.0,
            if hovered {
                tokens.border_medium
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
                        .with_style(LayoutStyle::row().w_full().min_w(0.0).gap(4.0))
                        .child(
                            label(split.label.clone(), 9.5, FontWeight::Medium, tokens.text_muted)
                                .with_letter_spacing_em(0.01)
                                .ellipsis(),
                        )
                        .child(spacer())
                        .child(
                            label(
                                format!("{}%", split.pct),
                                10.5,
                                FontWeight::SemiBold,
                                tone_text_color(ctx, split.tone),
                            )
                            .with_style(LayoutStyle::default().shrink(0.0)),
                        ),
                )
                .child(usage_track(
                    ctx,
                    &format!("chip:{key}:{}", split.label),
                    inner,
                    3.0,
                    split.remaining_pct as f32,
                    item.provider,
                    split.tone,
                    split.pacing.as_ref(),
                ));
        }
    } else {
        chip = chip.child(usage_track(
            ctx,
            &format!("chip:{key}:headline"),
            inner,
            3.0,
            item.headline_pct.unwrap_or(0) as f32,
            item.provider,
            item.tone,
            None,
        ));
    }
    chip
}

fn usage_popover(ctx: &RenderCtx<'_>, item: &ProviderUsageSummary) -> Option<Element> {
    let tokens = ctx.tokens;
    let name = item.provider.label();
    let (brand_icon, brand_color) = brand_icon_and_color(ctx, item.provider);
    let key = name.to_lowercase();
    let id = format!("dock-usage-{key}");
    popover(
        ctx.ui,
        &id,
        Placement {
            side: Side::Top,
            align: Align::End,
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
            let refresh_hovered = ctx.is_hovered(&refresh_id) && !loading;
            let mut refresh_btn = Element::row(Role::Button)
                .with_test_id(&refresh_id)
                .with_label(format!("Refresh {name} usage"))
                .with_action(DockAction::RefreshUsage(key.clone()).into())
                .with_focusable(true)
                .with_disabled(loading)
                .with_cursor(if loading {
                    CursorKind::Default
                } else {
                    CursorKind::Pointer
                })
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(7.0, 3.0))
                        .gap(4.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if refresh_hovered {
                    tokens.bg_surface_hover
                } else {
                    tokens.bg_surface
                })
                .with_border(Border::new(
                    1.0,
                    if refresh_hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(tokens.radius_sm)
                .child(Element::icon(
                    IconKind::Refresh,
                    if refresh_hovered {
                        tokens.text_primary
                    } else {
                        tokens.text_secondary
                    },
                    11.0,
                ))
                .child(label(
                    if loading { "Updating…" } else { "Refresh" },
                    10.5,
                    FontWeight::Medium,
                    if refresh_hovered {
                        tokens.text_primary
                    } else {
                        tokens.text_secondary
                    },
                ));
            if loading {
                refresh_btn = refresh_btn.with_effects(0.7, 0.0, 0.0);
            }
            let mut panel = Element::column(Role::Dialog)
                .with_label(format!("{name} usage"))
                .with_style(LayoutStyle::column().w(268.0).p(12.0).gap(8.0))
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .min_w(0.0)
                                .gap(6.0)
                                .align(Align::Center),
                        )
                        .child(
                            Element::row(Role::Region)
                                .with_style(
                                    LayoutStyle::row()
                                        .min_w(0.0)
                                        .align(Align::Center)
                                        .gap(6.0),
                                )
                                .child(Element::icon(brand_icon, brand_color, 13.0))
                                .child(
                                    label(
                                        format!("{name} usage"),
                                        12.0,
                                        FontWeight::SemiBold,
                                        tokens.text_strong,
                                    )
                                    .ellipsis(),
                                ),
                        )
                        .child(spacer())
                        .child(refresh_btn),
                );
            for group in &item.groups {
                if item.groups.len() > 1 {
                    panel = panel.child(
                        label(
                            group.name.to_uppercase(),
                            9.5,
                            FontWeight::SemiBold,
                            tokens.text_muted,
                        )
                        .with_letter_spacing_em(0.05)
                        .ellipsis(),
                    );
                }
                for bucket in &group.buckets {
                    let text_color = tone_text_color(ctx, bucket.tone);
                    let mut bucket_row = Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .min_w(0.0)
                                .gap(6.0)
                                .align(Align::Center),
                        )
                        .child(
                            label(
                                bucket.name.clone(),
                                11.0,
                                FontWeight::Regular,
                                tokens.text_primary,
                            )
                            .ellipsis(),
                        )
                        .child(spacer())
                        .child(
                            label(
                                format!("{}% left", bucket.remaining_pct.round()),
                                10.5,
                                FontWeight::SemiBold,
                                text_color,
                            )
                            .with_style(LayoutStyle::default().shrink(0.0)),
                        );
                    if let Some(pace) = &bucket.pacing {
                        bucket_row =
                            bucket_row.with_tooltip(format!("{}: {}", bucket.name, pace.summary));
                    }
                    panel = panel
                        .child(bucket_row)
                        .child(usage_track(
                            ctx,
                            &format!("pop:{key}:{}:{}", group.name, bucket.name),
                            244.0,
                            3.0,
                            bucket.remaining_pct as f32,
                            item.provider,
                            bucket.tone,
                            bucket.pacing.as_ref(),
                        ));
                    let pace = bucket.pacing.as_ref();
                    if bucket.reset_label.is_some() || pace.is_some() {
                        let over = pace.is_some_and(|p| p.status == PacingStatus::Over);
                        panel = panel.child(
                            Element::row(Role::Region)
                                .with_style(LayoutStyle::row().w_full().min_w(0.0).gap(6.0))
                                .child(
                                    label(
                                        bucket.reset_label.clone().unwrap_or_default(),
                                        9.5,
                                        FontWeight::Regular,
                                        tokens.text_muted,
                                    )
                                    .ellipsis(),
                                )
                                .child(spacer())
                                .child(
                                    label(
                                        pace.map(|p| p.short_label.clone()).unwrap_or_default(),
                                        9.5,
                                        FontWeight::Regular,
                                        if over {
                                            tokens.warning
                                        } else {
                                            tokens.text_muted
                                        },
                                    )
                                    .ellipsis(),
                                ),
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
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(6.0)
                        .padding(Edges::new(6.0, 0.0, 0.0, 0.0))
                        .align(Align::Center),
                )
                .child(label(fetched, 9.5, FontWeight::Regular, tokens.text_muted).ellipsis())
                .child(spacer());
            if !item.groups.is_empty() {
                foot = foot.child(link_button(
                    ctx,
                    &settings_id,
                    "Settings".to_string(),
                    open_settings,
                ));
            }
            panel.child(divider(tokens)).child(foot)
        },
    )
}

pub(super) fn usage(dock: &Dock<'_, '_>) -> Vec<Element> {
    let ctx = dock.ctx;
    let items = ctx.state.provider_usage();
    if items.is_empty() {
        return Vec::new();
    }
    let pad = if dock.elevated {
        Edges::new(8.0, 8.0, 8.0, 8.0)
    } else {
        Edges::new(4.0, 3.0, 6.0, 3.0)
    };
    let inner = dock.width - if dock.elevated { 18.0 } else { 6.0 };
    let width = ((inner - 6.0 * (items.len() as f32 - 1.0)) / items.len() as f32).floor();
    let mut row = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .gap(6.0)
            .align(Align::Start)
            .shrink(0.0),
    );
    row = row.children(items.iter().map(|item| usage_chip(ctx, item, width)));
    let heading_ink = if dock.active {
        ctx.tokens.text_secondary
    } else {
        ctx.tokens.text_muted
    };
    let mut section = Element::column(Role::Region)
        .with_label("Usage")
        .with_style(LayoutStyle::column().w_full().padding(pad).gap(4.0).shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().px(4.0))
                .child(
                    label("Usage", 11.0, FontWeight::Medium, heading_ink)
                        .with_letter_spacing_em(0.01),
                ),
        )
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

#[derive(Clone, Copy)]
enum MetricTone {
    Ok,
    Warning,
    Danger,
    Muted,
}

fn metric_tone(metric: &Metric, caps: bool) -> MetricTone {
    let Some(pct) = metric.pct else {
        return MetricTone::Muted;
    };
    let (danger, warning) = if caps {
        (metric.cap, metric.cap.saturating_sub(10))
    } else {
        (90, 75)
    };
    if pct >= danger {
        MetricTone::Danger
    } else if pct >= warning {
        MetricTone::Warning
    } else {
        MetricTone::Ok
    }
}

fn metric_fill_color(ctx: &RenderCtx<'_>, tone: MetricTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        MetricTone::Ok => tokens.success,
        MetricTone::Warning => tokens.warning,
        MetricTone::Danger => tokens.danger,
        MetricTone::Muted => Color::TRANSPARENT,
    }
}

fn metric_val_color(ctx: &RenderCtx<'_>, tone: MetricTone) -> Color {
    let tokens = ctx.tokens;
    match tone {
        MetricTone::Ok => tokens.text_primary,
        MetricTone::Warning => tokens.warning,
        MetricTone::Danger => tokens.danger,
        MetricTone::Muted => tokens.text_muted,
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

fn compute_summary(compute: Option<&ComputeSnapshot>, metrics: &[Metric; 3]) -> String {
    format!(
        "Performance: {}, {}",
        metrics
            .iter()
            .map(|m| format!("{} {}", m.label, pct_text(m.pct)))
            .collect::<Vec<_>>()
            .join(", "),
        badge_text(compute, metrics)
    )
}

struct WorkerSummary {
    online: usize,
    outdated: usize,
    text: String,
}

fn paused_tasks_on_worker(state: &roger_state::AppState, worker: &WorkerNodeView) -> usize {
    state
        .tasks
        .iter()
        .filter(|task| {
            task.status == OrchTaskStatus::Paused
                && (task.node_id.as_deref() == Some(worker.id.as_str())
                    || (task.node_id.is_none()
                        && task.node_name.as_deref() == Some(worker.name.as_str())))
        })
        .count()
}

fn worker_stage_badge(
    stage: LoadStage,
    tokens: &roger_core::ResolvedTokens,
) -> Option<(&'static str, Color)> {
    match stage {
        LoadStage::Open => Some(("Open", tokens.success)),
        LoadStage::Holding => Some(("Holding", tokens.warning)),
        LoadStage::Pausing => Some(("Pausing", tokens.danger)),
        LoadStage::Unknown => None,
    }
}

fn worker_metric_bar(
    ctx: &RenderCtx<'_>,
    worker_id: &str,
    key: &str,
    name: &'static str,
    pct: u8,
    cap: u8,
    caps_active: bool,
) -> Element {
    let tokens = ctx.tokens;
    let metric = Metric {
        label: name,
        pct: Some(pct),
        cap,
        detail: None,
    };
    let tone = metric_tone(&metric, caps_active);
    let fill = metric_fill_color(ctx, tone);
    let val = metric_val_color(ctx, tone);
    Element::row(Role::Region)
        .with_test_id(format!("dock-worker-bar-{worker_id}-{key}"))
        .with_label(format!("{name} {pct}% (cap {cap}%)"))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            label(name, 9.5, FontWeight::Medium, tokens.text_muted)
                .with_style(LayoutStyle::default().w(26.0).shrink(0.0)),
        )
        .child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(136.0).shrink(0.0))
                .child(track(
                    ctx,
                    &format!("perf-worker:{worker_id}:{key}"),
                    136.0,
                    3.0,
                    f32::from(pct),
                    fill,
                    Some((f32::from(cap), caps_active)),
                )),
        )
        .child(spacer())
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().gap(2.0).align(Align::Center).shrink(0.0))
                .child(text_lh(
                    format!("{pct}%"),
                    9.5,
                    FontWeight::SemiBold,
                    1.15,
                    val,
                ))
                .child(text_lh(
                    format!("/{cap}%"),
                    9.0,
                    FontWeight::Regular,
                    1.15,
                    tokens.text_muted,
                )),
        )
}

fn machine_badge(text: &'static str, color: Color) -> Element {
    Element::row(Role::Badge)
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(5.0, 1.0))
                .shrink(0.0)
                .min_w(0.0)
                .max_w_full(),
        )
        .with_background(color.with_alpha(0.14))
        .with_radius(999.0)
        .child(label(text, 9.0, FontWeight::SemiBold, color).ellipsis())
}

fn machine_card(
    tokens: &roger_core::ResolvedTokens,
    test_id: String,
    name: &str,
    dot: Color,
    badges: Vec<Element>,
    detail: String,
) -> Element {
    let left = wrapping_row(5.0)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .gap(5.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .max_w_full(),
                )
                .child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                        .with_background(dot)
                        .with_radius(2.5),
                )
                .child(
                    label(
                        name.to_string(),
                        10.0,
                        FontWeight::Medium,
                        tokens.text_primary,
                    )
                    .ellipsis(),
                ),
        )
        .children(badges);
    Element::column(Role::Region)
        .with_test_id(test_id.clone())
        .with_label(name.to_string())
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(6.0, 5.0))
                .gap(4.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface.with_alpha(0.6))
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(
            split_wrapping_row(5.0).child(left).child(
                label(detail.clone(), 9.5, FontWeight::Regular, tokens.text_muted)
                    .ellipsis()
                    .with_style(LayoutStyle::default().shrink(0.0).max_w_full())
                    .with_test_id(format!("{test_id}-detail"))
                    .with_label(detail),
            ),
        )
}

fn hub_card(
    ctx: &RenderCtx<'_>,
    compute: Option<&ComputeSnapshot>,
    metrics: &[Metric; 3],
) -> Option<Element> {
    let tokens = ctx.tokens;
    let (name, away) = match ctx.state.machine_role() {
        MachineRole::Hub => (Some(ctx.state.this_machine.name.trim()), false),
        MachineRole::Member => (
            ctx.state.effective_hub_name(),
            ctx.state.is_member_hub_away(),
        ),
        _ => return None,
    };
    let name = name.filter(|n| !n.is_empty()).unwrap_or("Hub");
    let local = ctx.state.machine_role() == MachineRole::Hub;
    let (status, color) = if away {
        ("Away", tokens.text_muted)
    } else if local && is_paused(compute) {
        ("Paused", tokens.warning)
    } else {
        ("Online", tokens.success)
    };
    let detail = match compute.filter(|_| local) {
        Some(c) => format!("{} running", c.active_tasks),
        None if local => "Sampling…".to_string(),
        None => String::new(),
    };
    let mut card = machine_card(
        tokens,
        "dock-hub".to_string(),
        name,
        color,
        vec![
            machine_badge("Hub", tokens.accent_color),
            machine_badge(status, color).with_test_id("dock-hub-status"),
        ],
        detail,
    );
    if local && compute.is_some() {
        let caps = compute.is_some_and(|c| c.caps_enabled);
        for (key, metric) in ["cpu", "gpu", "ram"].into_iter().zip(metrics) {
            if let Some(pct) = metric.pct {
                card = card.child(worker_metric_bar(
                    ctx,
                    "hub",
                    key,
                    metric.label,
                    pct,
                    metric.cap,
                    caps,
                ));
            }
        }
    }
    Some(card)
}

fn roster_card(ctx: &RenderCtx<'_>, worker: &HubWorkerView, away: bool) -> Element {
    let tokens = ctx.tokens;
    let (color, detail) = match worker.status {
        _ if away => (tokens.text_muted, "Unknown".to_string()),
        WorkerNodeStatus::Online => (tokens.success, format!("{} running", worker.active_slots)),
        WorkerNodeStatus::Degraded => (tokens.warning, format!("{} running", worker.active_slots)),
        WorkerNodeStatus::Draining => (tokens.warning, "Draining".to_string()),
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => {
            (tokens.text_muted, "Offline".to_string())
        }
    };
    machine_card(
        tokens,
        format!("dock-worker-{}", worker.id),
        &worker.name,
        color,
        Vec::new(),
        detail,
    )
}

fn is_worker_online(worker: &WorkerNodeView) -> bool {
    matches!(
        worker.status,
        WorkerNodeStatus::Online | WorkerNodeStatus::Degraded
    )
}

fn worker_has_version_mismatch(worker: &WorkerNodeView) -> bool {
    worker.update_available
        || worker.mismatch.is_some()
        || worker
            .capabilities
            .worker_version
            .as_deref()
            .map(str::trim)
            .is_some_and(|version| !version.is_empty() && version != env!("CARGO_PKG_VERSION"))
}

fn worker_summary(workers: &[WorkerNodeView]) -> Option<WorkerSummary> {
    if workers.is_empty() {
        return None;
    }
    let online = workers.iter().filter(|w| is_worker_online(w)).count();
    let outdated = workers
        .iter()
        .filter(|w| is_worker_online(w) && worker_has_version_mismatch(w))
        .count();
    let (active, max) = workers.iter().fold((0, 0), |(active, max), w| {
        (
            active + w.telemetry.active_slots,
            max + effective_worker_max_slots(w),
        )
    });
    Some(WorkerSummary {
        online,
        outdated,
        text: format!("{online} online · {active}/{max} remote"),
    })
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
    let caps = compute.is_some_and(|c| c.caps_enabled);
    let metrics = metrics(compute);
    let badge = badge_text(compute, &metrics);
    let paused = is_paused(compute);
    let summary = compute_summary(compute, &metrics);
    let compact = ctx.state.perf_display_style == PerfDisplayStyle::Compact;
    let pad = if dock.elevated {
        Edges::new(6.0, 8.0, 8.0, 8.0)
    } else if compact {
        Edges::new(2.0, 3.0, 6.0, 3.0)
    } else {
        Edges::new(4.0, 3.0, 6.0, 3.0)
    };
    let inner = dock.width - if dock.elevated { 18.0 } else { 6.0 };
    let open = ctx.ui.popovers.anchor(COMPUTE_POPOVER).is_some();
    let active = open || ctx.is_hovered(COMPUTE_STRIP);
    let border = if active {
        tokens.border_medium
    } else {
        tokens.border_subtle
    };
    let chip_bg = if active {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface.with_alpha(0.78)
    };
    let mut trigger = Element::row(Role::Button)
        .with_test_id(COMPUTE_STRIP)
        .with_label(summary.clone())
        .with_action(toggle_compute())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_tooltip(summary)
        .with_style(LayoutStyle::row().w_full().gap(5.0).align(Align::Center));
    if compact {
        trigger = trigger
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .padding(Edges::xy(8.0, 5.0))
                    .gap(6.0)
                    .align(Align::Center)
                    .clip(),
            )
            .with_background(chip_bg)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm);
        for (idx, metric) in metrics.iter().enumerate() {
            if idx > 0 {
                trigger = trigger.child(label("·", 9.0, FontWeight::Regular, tokens.text_muted));
            }
            let tone = metric_tone(metric, caps);
            let dot_color = match tone {
                MetricTone::Ok => tokens.success,
                MetricTone::Warning => tokens.warning,
                MetricTone::Danger => tokens.danger,
                MetricTone::Muted => tokens.text_muted,
            };
            trigger = trigger.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().gap(3.0).align(Align::Center))
                    .child(
                        Element::container(Role::Region)
                            .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                            .with_background(dot_color)
                            .with_radius(2.5),
                    )
                    .child(label(
                        metric.label,
                        9.5,
                        FontWeight::Medium,
                        tokens.text_muted,
                    ))
                    .child(label(
                        pct_text(metric.pct),
                        10.0,
                        FontWeight::SemiBold,
                        metric_val_color(ctx, tone),
                    )),
            );
        }
        let pill = match compute {
            None => "—".to_string(),
            Some(c) if c.queue_paused || c.throttled => "Paused".to_string(),
            Some(c) if c.auto_paused_tasks > 0 => format!("Paused ({})", c.auto_paused_tasks),
            Some(c) => format!("{}/{}", c.active_tasks, c.max_concurrent_tasks),
        };
        trigger = trigger.child(spacer()).child(
            Element::row(Role::Badge)
                .with_style(LayoutStyle::row().padding(Edges::xy(5.0, 1.0)).shrink(0.0))
                .with_background(if paused {
                    tokens.warning.with_alpha(0.14)
                } else {
                    tokens.bg_surface_active
                })
                .with_radius(999.0)
                .child(label(
                    pill,
                    9.5,
                    FontWeight::SemiBold,
                    if paused {
                        tokens.warning
                    } else {
                        tokens.text_secondary
                    },
                )),
        );
    } else {
        let chip_width = (inner - 10.0) / 3.0;
        for metric in &metrics {
            let tone = metric_tone(metric, caps);
            let fill = metric_fill_color(ctx, tone);
            let val = metric_val_color(ctx, tone);
            trigger = trigger.child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w(chip_width)
                            .min_w(0.0)
                            .padding(Edges::new(5.0, 6.0, 6.0, 6.0))
                            .gap(5.0)
                            .shrink(0.0),
                    )
                    .with_background(chip_bg)
                    .with_border(Border::new(1.0, border))
                    .with_radius(tokens.radius_sm)
                    .child(
                        Element::row(Role::Region)
                            .with_style(LayoutStyle::row().w_full().align(Align::Start))
                            .child(
                                text_lh(
                                    metric.label,
                                    9.5,
                                    FontWeight::Medium,
                                    1.15,
                                    tokens.text_muted,
                                )
                                .with_letter_spacing_em(0.02)
                                .with_style(LayoutStyle::default().margin(Edges::new(
                                    2.0, 0.0, 0.0, 0.0,
                                ))),
                            )
                            .child(spacer())
                            .child(text_lh(
                                pct_text(metric.pct),
                                10.5,
                                if matches!(tone, MetricTone::Muted) {
                                    FontWeight::Medium
                                } else {
                                    FontWeight::SemiBold
                                },
                                1.15,
                                val,
                            )),
                    )
                    .child(track(
                        ctx,
                        &format!("perf-strip:{}", metric.label),
                        (chip_width - 14.0).max(0.0),
                        3.0,
                        f32::from(metric.pct.unwrap_or(0)),
                        fill,
                        Some((f32::from(metric.cap), caps)),
                    )),
            );
        }
    }
    let heading_ink = if dock.active {
        tokens.text_secondary
    } else {
        tokens.text_muted
    };
    let mut section = Element::column(Role::Region)
        .with_label("Performance")
        .with_style(LayoutStyle::column().w_full().padding(pad).gap(4.0).shrink(0.0));
    if !compact {
        let mut badge_row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .gap(3.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(1.0),
            );
        if paused {
            badge_row = badge_row.child(Element::icon(IconKind::Pause, tokens.warning, 9.0));
        }
        badge_row = badge_row.child(
            text_lh(
                badge,
                10.0,
                FontWeight::Medium,
                1.45,
                if paused {
                    tokens.warning
                } else {
                    tokens.text_muted
                },
            )
            .ellipsis(),
        );
        section = section.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .px(4.0)
                        .gap(6.0)
                        .align(Align::Center),
                )
                .child(
                    text_lh("Performance", 11.0, FontWeight::Medium, 1.45, heading_ink)
                        .with_letter_spacing_em(0.01)
                        .with_style(LayoutStyle::default().shrink(0.0)),
                )
                .child(spacer())
                .child(badge_row),
        );
    }
    section = section.child(trigger);
    if let Some(workers) = worker_summary(&ctx.state.workers) {
        let hovered = ctx.is_hovered("dock-workers-pill");
        let mismatch = workers.outdated > 0;
        let dot_color = if mismatch {
            tokens.warning
        } else if workers.online > 0 {
            tokens.success
        } else {
            tokens.text_muted
        };
        let ink = if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let icon_color = if mismatch { tokens.warning } else { ink };
        let bg = if mismatch {
            tokens.warning.with_alpha(if hovered { 0.16 } else { 0.10 })
        } else if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface.with_alpha(0.78)
        };
        let border = if mismatch {
            tokens.warning.with_alpha(if hovered { 0.52 } else { 0.36 })
        } else if hovered {
            tokens.border_medium
        } else {
            tokens.border_subtle
        };
        let full_label = if mismatch {
            format!(
                "Worker nodes: {} · {} outdated (version mismatch)",
                workers.text, workers.outdated
            )
        } else {
            format!("Worker nodes: {}", workers.text)
        };
        let mut pill = Element::row(Role::Button)
            .with_test_id("dock-workers-pill")
            .with_label(full_label.clone())
            .with_action(toggle_compute())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_tooltip(full_label)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .padding(Edges::xy(7.0, 4.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(bg)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                    .with_background(dot_color)
                    .with_radius(2.5),
            )
            .child(Element::icon(IconKind::Server, icon_color, 10.0))
            .child(
                label(workers.text, 10.0, FontWeight::Medium, ink)
                    .ellipsis()
                    .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
            );
        if mismatch {
            pill = pill.child(
                Element::row(Role::Badge)
                    .with_style(LayoutStyle::row().padding(Edges::xy(5.0, 1.0)).shrink(0.0))
                    .with_background(tokens.warning.with_alpha(0.16))
                    .with_radius(999.0)
                    .child(label(
                        format!("{} outdated", workers.outdated),
                        9.5,
                        FontWeight::SemiBold,
                        tokens.warning,
                    )),
            );
        }
        section = section.child(pill);
    }
    section.children(compute_popover(ctx, compute, &metrics))
}

fn compute_popover(
    ctx: &RenderCtx<'_>,
    compute: Option<&ComputeSnapshot>,
    metrics: &[Metric; 3],
) -> Option<Element> {
    let placement = if ctx.is_compact() {
        Placement {
            side: Side::Bottom,
            align: Align::End,
            ..Default::default()
        }
    } else {
        // why: beside the dock the panel gets the window's full height, which its workers need.
        Placement {
            side: Side::Left,
            align: Align::End,
            offset: 10.0,
        }
    };
    popover(ctx.ui, COMPUTE_POPOVER, placement, ctx.tokens, || {
        compute_panel(ctx, compute, metrics)
    })
}

fn summary_half(ctx: &RenderCtx<'_>, id: &str, name: String, action: Option<UiAction>) -> Element {
    let tokens = ctx.tokens;
    let role = if action.is_some() {
        Role::Button
    } else {
        Role::Region
    };
    let hovered = action.is_some() && (ctx.is_hovered(id) || ctx.is_focused(id));
    let mut half = Element::row(role)
        .with_test_id(id)
        .with_label(name)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .w(0.0)
                .min_w(0.0)
                .h(SUMMARY_HEIGHT)
                .px(8.0)
                .gap(6.0)
                .align(Align::Center)
                .clip(),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface.with_alpha(0.78)
        })
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm);
    if let Some(action) = action {
        half = half
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer);
    }
    half
}

fn summary_value(text: String, color: Color) -> Element {
    label(text, 11.0, FontWeight::SemiBold, color).with_style(LayoutStyle::default().shrink(0.0))
}

fn usage_half(ctx: &RenderCtx<'_>, item: Option<&ProviderUsageSummary>) -> Element {
    let tokens = ctx.tokens;
    let id = "dock-summary-usage";
    let (icon, icon_color, name, value, tone) = match item {
        Some(item) => {
            let (icon, color) = brand_icon_and_color(ctx, item.provider);
            let value = match item.headline_pct {
                Some(_) if item.state == UsageState::Ready => format!("{} left", chip_value(item)),
                _ => chip_value(item),
            };
            (icon, color, item.provider.label(), value, item.tone)
        }
        None => (
            IconKind::Gauge,
            tokens.text_muted,
            "Usage",
            "—".to_string(),
            UsageTone::Muted,
        ),
    };
    let spoken = match item {
        Some(_) => format!("{name} usage: {value}"),
        None => format!("Usage: {value}"),
    };
    let action = item.map(|item| {
        UiAction::Ui(UiCommand::TogglePopover {
            id: format!("dock-usage-{}", item.provider.label().to_lowercase()),
            anchor: AnchorTo::Node(id.to_string()),
        })
    });
    summary_half(ctx, id, spoken, action)
        .child(Element::icon(icon, icon_color, 11.0))
        .child(label(name, 11.0, FontWeight::Medium, tokens.text_secondary).ellipsis())
        .child(spacer())
        .child(summary_value(value, tone_text_color(ctx, tone)))
}

fn compute_half(
    ctx: &RenderCtx<'_>,
    compute: Option<&ComputeSnapshot>,
    metrics: &[Metric; 3],
) -> Element {
    let tokens = ctx.tokens;
    let slots = match compute {
        None => "— slots".to_string(),
        Some(c) if c.queue_paused || c.throttled => "Paused".to_string(),
        Some(c) if c.auto_paused_tasks > 0 => format!("Paused ({})", c.auto_paused_tasks),
        Some(c) => format!("{}/{} slots", c.active_tasks, c.max_concurrent_tasks),
    };
    let ink = if is_paused(compute) {
        tokens.warning
    } else if compute.is_some() {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let ram = &metrics[2];
    let caps = compute.is_some_and(|c| c.caps_enabled);
    summary_half(
        ctx,
        COMPUTE_STRIP,
        compute_summary(compute, metrics),
        Some(toggle_compute()),
    )
    .child(summary_value(slots, ink))
    .child(spacer())
    .child(summary_value(
        format!("{} {}", ram.label, pct_text(ram.pct)),
        metric_val_color(ctx, metric_tone(ram, caps)),
    ))
}

pub(super) fn summary(dock: &Dock<'_, '_>) -> Element {
    let ctx = dock.ctx;
    let items = ctx.state.provider_usage();
    let lowest = items
        .iter()
        .min_by_key(|item| item.headline_pct.unwrap_or(i64::MAX));
    let reading = ctx.state.compute_reading();
    let compute = reading.as_ref();
    let metrics = metrics(compute);
    let pad = if dock.elevated {
        Edges::new(8.0, 8.0, 4.0, 8.0)
    } else {
        Edges::new(4.0, 3.0, 0.0, 3.0)
    };
    Element::column(Role::Region)
        .with_label("Usage and performance")
        .with_style(LayoutStyle::column().w_full().padding(pad).shrink(0.0))
        .child(
            Element::row(Role::Region)
                .with_test_id("dock-summary")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .h(SUMMARY_HEIGHT)
                        .gap(6.0)
                        .shrink(0.0),
                )
                .child(usage_half(ctx, lowest))
                .child(compute_half(ctx, compute, &metrics)),
        )
        .children(items.iter().filter_map(|item| usage_popover(ctx, item)))
        .children(compute_popover(ctx, compute, &metrics))
}

fn switch_row(
    ctx: &RenderCtx<'_>,
    id: &str,
    name: &str,
    icon: Option<IconKind>,
    on: bool,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let mut left = Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(5.0).align(Align::Center));
    if let Some(icon) = icon {
        left = left.child(Element::icon(icon, tokens.text_secondary, 11.0));
    }
    left = left.child(label(name, 11.0, FontWeight::Medium, tokens.text_secondary));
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
                .h(20.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween),
        )
        .child(left)
        .child(crate::features::settings::widgets::switch_sm_animated(
            ctx.ui, id, on, tokens,
        ))
}

fn compute_panel(
    ctx: &RenderCtx<'_>,
    compute: Option<&ComputeSnapshot>,
    metrics: &[Metric; 3],
) -> Element {
    let tokens = ctx.tokens;
    let caps = compute.is_some_and(|c| c.caps_enabled);
    let paused = is_paused(compute);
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
    let mut panel = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().p(10.0).gap(10.0).shrink(0.0))
        .child(
            split_wrapping_row(6.0)
                .child(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .gap(6.0)
                                .align(Align::Center)
                                .min_w(0.0)
                                .max_w_full(),
                        )
                        .child(Element::icon(IconKind::Cpu, tokens.text_strong, 13.0))
                        .child(
                            label(
                                "Performance",
                                12.0,
                                FontWeight::SemiBold,
                                tokens.text_strong,
                            )
                            .ellipsis(),
                        ),
                )
                .child(
                    label(
                        slots,
                        10.0,
                        FontWeight::Medium,
                        if paused {
                            tokens.warning
                        } else {
                            tokens.text_muted
                        },
                    )
                    .ellipsis()
                    .with_style(LayoutStyle::default().shrink(0.0).max_w_full()),
                ),
        );
    if let Some(c) = compute.filter(|_| paused) {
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
        panel = panel.child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(8.0, 6.0))
                        .gap(6.0)
                        .align(Align::Center),
                )
                .with_background(tokens.warning.with_alpha(0.14))
                .with_border(Border::new(1.0, tokens.warning.with_alpha(0.36)))
                .with_radius(tokens.radius_sm)
                .child(Element::icon(IconKind::Pause, tokens.warning, 11.0))
                .child(
                    paragraph(parts.join(" "), 11.0, tokens.warning, 1.3)
                        .with_style(LayoutStyle::default().grow(1.0).min_w(0.0)),
                ),
        );
    }
    let mut metrics_col =
        Element::column(Role::Region).with_style(LayoutStyle::column().w_full().gap(8.0));
    for metric in metrics {
        let tone = metric_tone(metric, caps);
        let fill = metric_fill_color(ctx, tone);
        let val = metric_val_color(ctx, tone);
        let mut head = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .gap(6.0)
                    .align(Align::Center),
            )
            .child(
                label(
                    metric.label,
                    11.0,
                    FontWeight::Medium,
                    tokens.text_primary,
                )
                .with_style(LayoutStyle::default().shrink(0.0)),
            );
        if let Some(detail) = &metric.detail {
            head = head.child(
                label(
                    detail.clone(),
                    10.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )
                .ellipsis(),
            );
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
        metrics_col = metrics_col.child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().gap(3.0))
                .child(
                    head.child(spacer()).child(
                        Element::row(Role::Region)
                            .with_style(LayoutStyle::row().gap(3.0).align(Align::Center).shrink(0.0))
                            .child(text_lh(
                                pct_text(metric.pct),
                                10.5,
                                FontWeight::SemiBold,
                                1.15,
                                val,
                            ))
                            .child(text_lh(
                                format!("/ {}%", metric.cap),
                                10.5,
                                FontWeight::Regular,
                                1.15,
                                tokens.text_muted,
                            )),
                    ),
                )
                .child(track(
                    ctx,
                    &format!("perf-pop:{}", metric.label),
                    248.0,
                    4.0,
                    f32::from(metric.pct.unwrap_or(0)),
                    fill,
                    Some((f32::from(metric.cap), caps)),
                ))
                .child(text_lh(sub, 10.0, FontWeight::Regular, 1.45, tokens.text_muted)),
        );
    }
    panel = panel.child(metrics_col);
    let hub = hub_card(ctx, compute, metrics);
    let roster = match ctx.state.machine_role() {
        MachineRole::Member if ctx.state.workers.is_empty() => {
            ctx.state.features.settings.hub.workers.as_slice()
        }
        _ => &[],
    };
    if hub.is_some() || !ctx.state.workers.is_empty() {
        let routing_label = match ctx
            .state
            .settings
            .as_ref()
            .map(|s| s.node_routing_mode)
            .unwrap_or_default()
        {
            NodeRoutingMode::Balanced => "Balanced",
            NodeRoutingMode::PreferWorkers => "Prefer workers",
            NodeRoutingMode::LocalFirst => "Local first",
        };
        let mut workers_block = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(8.0))
            .child(divider(tokens));
        let mut worker_inner = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(5.0))
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .min_w(0.0)
                            .gap(6.0)
                            .align(Align::Center),
                    )
                    .child(
                        Element::row(Role::Region)
                            .with_style(
                                LayoutStyle::row()
                                    .gap(5.0)
                                    .align(Align::Center)
                                    .min_w(0.0)
                                    .shrink(1.0),
                            )
                            .child(Element::icon(IconKind::Server, tokens.text_secondary, 11.0))
                            .child(
                                label(
                                    format!("Machines · {routing_label}"),
                                    11.0,
                                    FontWeight::Medium,
                                    tokens.text_secondary,
                                )
                                .ellipsis(),
                            ),
                    )
                    .child(spacer())
                    .child(link_button(
                        ctx,
                        "dock-manage-workers",
                        "Manage".to_string(),
                        UiAction::OpenSettings(SettingsSection::Workers),
                    )),
            );
        let away = ctx.state.is_member_hub_away();
        worker_inner = worker_inner
            .children(hub)
            .children(roster.iter().map(|w| roster_card(ctx, w, away)));
        for worker in &ctx.state.workers {
            let online = is_worker_online(worker);
            let mismatch = online && worker_has_version_mismatch(worker);
            let color = if mismatch {
                tokens.warning
            } else {
                match worker.status {
                    WorkerNodeStatus::Online => tokens.success,
                    WorkerNodeStatus::Degraded | WorkerNodeStatus::Draining => tokens.warning,
                    WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown => tokens.text_muted,
                }
            };
            let telemetry = &worker.telemetry;
            let paused_count = paused_tasks_on_worker(ctx.state, worker);
            let counts_text = if online {
                if paused_count > 0 {
                    format!(
                        "{} running · {} paused",
                        telemetry.active_slots, paused_count
                    )
                } else {
                    format!("{} running", telemetry.active_slots)
                }
            } else {
                match worker.status {
                    WorkerNodeStatus::Draining => "Draining".to_string(),
                    _ => "Offline".to_string(),
                }
            };
            let mut left = wrapping_row(5.0).child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .gap(5.0)
                            .align(Align::Center)
                            .min_w(0.0)
                            .max_w_full(),
                    )
                    .child(
                        Element::container(Role::Region)
                            .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                            .with_background(color)
                            .with_radius(2.5),
                    )
                    .child(
                        label(
                            worker.name.clone(),
                            10.0,
                            FontWeight::Medium,
                            tokens.text_primary,
                        )
                        .ellipsis(),
                    ),
            );
            if online {
                if let Some((stage_label, stage_color)) = telemetry
                    .load
                    .as_ref()
                    .and_then(|load| worker_stage_badge(load.stage, tokens))
                {
                    left = left.child(
                        Element::row(Role::Badge)
                            .with_test_id(format!("dock-worker-stage-{}", worker.id))
                            .with_label(stage_label)
                            .with_style(
                                LayoutStyle::row()
                                    .padding(Edges::xy(5.0, 1.0))
                                    .shrink(0.0)
                                    .min_w(0.0)
                                    .max_w_full(),
                            )
                            .with_background(stage_color.with_alpha(0.14))
                            .with_radius(999.0)
                            .child(
                                label(stage_label, 9.0, FontWeight::SemiBold, stage_color)
                                    .ellipsis(),
                            ),
                    );
                }
            }
            if mismatch {
                left = left.child(
                    Element::row(Role::Badge)
                        .with_tooltip("Worker build or version does not match hub")
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(4.0, 1.0))
                                .shrink(0.0)
                                .min_w(0.0)
                                .max_w_full(),
                        )
                        .with_background(tokens.warning.with_alpha(0.14))
                        .with_radius(999.0)
                        .child(
                            label("Outdated", 9.0, FontWeight::SemiBold, tokens.warning)
                                .ellipsis(),
                        ),
                );
            }
            let head = split_wrapping_row(5.0).child(left).child(
                label(
                    counts_text.clone(),
                    9.5,
                    FontWeight::Regular,
                    if paused_count > 0 && online {
                        tokens.warning
                    } else {
                        tokens.text_muted
                    },
                )
                .ellipsis()
                .with_style(LayoutStyle::default().shrink(0.0).max_w_full())
                .with_test_id(format!("dock-worker-counts-{}", worker.id))
                .with_label(counts_text),
            );
            let mut card = Element::column(Role::Region)
                .with_test_id(format!("dock-worker-{}", worker.id))
                .with_label(worker.name.clone())
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(6.0, 5.0))
                        .gap(4.0)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface.with_alpha(0.6))
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_sm)
                .child(head);
            let mut update = worker_update(ctx, worker);
            if online {
                if let Some(load) = telemetry.load.as_ref() {
                    if matches!(load.stage, LoadStage::Holding | LoadStage::Pausing) {
                        if let Some(reason) =
                            load.reason.as_deref().map(str::trim).filter(|r| !r.is_empty())
                        {
                            let reason_color = if load.stage == LoadStage::Pausing {
                                tokens.danger
                            } else {
                                tokens.warning
                            };
                            card = card.child(
                                paragraph(reason, 9.5, reason_color, 1.3)
                                    .with_test_id(format!("dock-worker-reason-{}", worker.id))
                                    .with_label(reason),
                            );
                        }
                    }
                }
                card = card.children(update.take());
                let load_caps = telemetry.load.as_ref().map(|l| l.caps);
                let cap_or = |val: Option<u8>, default: u8| val.filter(|v| *v > 0).unwrap_or(default);
                let cpu_cap = cap_or(load_caps.map(|c| c.cpu_pct), 90);
                let gpu_cap = cap_or(load_caps.map(|c| c.gpu_pct), 85);
                let ram_cap = cap_or(load_caps.map(|c| c.ram_pct), 85);
                let caps_active = telemetry.load.is_some() || caps;
                card = card.child(worker_metric_bar(
                    ctx,
                    &worker.id,
                    "cpu",
                    "CPU",
                    clamp_pct(telemetry.cpu_pct),
                    cpu_cap,
                    caps_active,
                ));
                if let Some(gpu_pct) = telemetry.gpu_pct {
                    card = card.child(worker_metric_bar(
                        ctx,
                        &worker.id,
                        "gpu",
                        "GPU",
                        clamp_pct(gpu_pct),
                        gpu_cap,
                        caps_active,
                    ));
                }
                card = card.child(worker_metric_bar(
                    ctx,
                    &worker.id,
                    "ram",
                    "RAM",
                    clamp_pct(telemetry.ram_pct),
                    ram_cap,
                    caps_active,
                ));
            }
            card = card.children(update);
            worker_inner = worker_inner.child(card);
        }
        workers_block = workers_block.child(worker_inner);
        panel = panel.child(workers_block);
    }
    let compact = ctx.state.perf_display_style == PerfDisplayStyle::Compact;
    let style_button = |id: &str, name: &str, on: bool, value: &str| {
        let hovered = ctx.is_hovered(id) || ctx.is_focused(id);
        let ink = if on {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let mut btn = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_selected(on)
            .with_action(DockAction::SetStripStyle(value.to_string()).into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::row().padding(Edges::xy(7.0, 2.0)).align(Align::Center))
            .with_radius(4.0)
            .with_background(if on {
                tokens.bg_track_active
            } else {
                Color::TRANSPARENT
            })
            .child(label(name, 10.0, FontWeight::Medium, ink));
        if on && tokens.theme == ThemeMode::Light {
            btn = btn.with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: Color::rgba(0.0, 0.0, 0.0, 0.08),
            });
        }
        btn
    };
    let paused_by_user = ctx.state.perf_pause_queue;
    let state = ctx.state;
    let toggle = |key: &str| UiAction::ToggleSettingBool(key.to_string());
    let controls = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w_full().gap(8.0))
        .child(divider(tokens))
        .child(
            Element::row(Role::Region)
                .with_label("Display style")
                .with_style(LayoutStyle::row().w_full().gap(4.0).align(Align::Center))
                .child(label(
                    "Display style",
                    11.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ))
                .child(spacer())
                .child(
                    Element::row(Role::Region)
                        .with_style(LayoutStyle::row().p(2.0).align(Align::Center))
                        .with_background(tokens.bg_track)
                        .with_border(Border::new(1.0, tokens.border_subtle))
                        .with_radius(tokens.radius_sm)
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
                ),
        )
        .child(switch_row(
            ctx,
            "dock-pause-queue",
            "Pause compute queue",
            Some(if paused_by_user {
                IconKind::Play
            } else {
                IconKind::Pause
            }),
            paused_by_user,
            toggle("perf_pause_queue"),
        ))
        .child(
            switch_row(
                ctx,
                "dock-auto-pause",
                "Auto-pause running threads",
                None,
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
                None,
                state.perf_auto_pilot,
                toggle("perf_auto_pilot"),
            )
            .with_tooltip(crate::features::linear::AUTOPILOT_HINT),
        );
    panel = panel.child(controls);
    let footnote = match compute {
        None => "Waiting for telemetry",
        Some(c) if c.caps_enabled => "Caps active",
        Some(_) => "Caps off",
    };
    let settings_hovered = ctx.is_hovered("dock-compute-settings");
    let settings_ink = if settings_hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let panel = panel.child(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(6.0))
            .child(divider(tokens))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().align(Align::Center))
                    .child(label(
                        footnote,
                        10.0,
                        FontWeight::Regular,
                        tokens.text_muted,
                    ))
                    .child(spacer())
                    .child(
                        Element::row(Role::Button)
                            .with_test_id("dock-compute-settings")
                            .with_label("Settings")
                            .with_action(UiAction::OpenSettings(SettingsSection::Providers))
                            .with_focusable(true)
                            .with_cursor(CursorKind::Pointer)
                            .with_style(LayoutStyle::row().gap(4.0).align(Align::Center))
                            .child(Element::icon(IconKind::Settings2, settings_ink, 11.0))
                            .child(label("Settings", 10.0, FontWeight::Medium, settings_ink)),
                    ),
            ),
    );
    Element::column(Role::Dialog)
        .with_label("Performance and compute caps")
        .with_style(LayoutStyle::column().w(268.0).min_h(0.0))
        .child(
            scroll_area(ctx.ui, "dock-compute-scroll", tokens)
                .with_style(LayoutStyle::column().w_full().min_h(0.0).clip())
                .child(panel),
        )
}

fn worker_update(ctx: &RenderCtx<'_>, worker: &WorkerNodeView) -> Option<Element> {
    let tokens = ctx.tokens;
    let id = &worker.id;
    let status = &worker.update_status;
    let line = |text: &str, color: Color| {
        label(text, 9.5, FontWeight::Medium, color)
            .ellipsis()
            .with_test_id(format!("dock-worker-update-state-{id}"))
            .with_label(text)
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0))
    };
    let row = || {
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().min_w(0.0).gap(6.0).align(Align::Center))
    };
    let progress = match status.state {
        WorkerUpdateState::Uploading => Some("Uploading the new build…"),
        WorkerUpdateState::Building => Some("Building the new version…"),
        WorkerUpdateState::Restarting => Some("Restarting…"),
        _ => None,
    };
    if let Some(progress) = progress {
        return Some(row().child(line(progress, tokens.accent_text)));
    }
    if !is_worker_online(worker) {
        return None;
    }
    let failed = status.state == WorkerUpdateState::Failed;
    let waiting = status.state == WorkerUpdateState::WaitingForIdle;
    let unsupported = status.state == WorkerUpdateState::Unsupported;
    if !(failed || waiting || unsupported || worker_has_version_mismatch(worker)) {
        return None;
    }
    if is_manual_only(worker) {
        return Some(
            row().child(
                line("Update by hand", tokens.warning)
                    .with_tooltip(manual_only_reason(worker)),
            ),
        );
    }
    let busy = waiting || is_busy(ctx.state, worker);
    let locked = ctx.state.hub_transfer_locked();
    let view = View {
        ctx,
        state: ctx.state,
        tokens,
        search: Search::default(),
    };
    let key = format!("{FORCE_UPDATE_KEY}{id}");
    let confirming = ctx.state.features.settings.draft.confirming.as_deref() == Some(&key);
    if busy && confirming && !locked {
        return Some(force_update_confirm(&view, worker));
    }
    let upgrade = WorkerCommand::Upgrade { id: id.clone() };
    let pending = ctx.state.is_loading(upgrade.clone())
        || ctx
            .state
            .is_loading(WorkerCommand::ForceUpgrade { id: id.clone() });
    let (button_id, text) = if busy {
        (format!("dock-worker-force-{id}"), "Force update")
    } else {
        (format!("dock-worker-update-{id}"), "Update")
    };
    let action_button = if pending || locked {
        view.disabled_button_sized(
            &button_id,
            if pending { "Starting…" } else { text },
            ButtonVariant::Secondary,
            BtnSize::Xs,
            true,
        )
    } else {
        let action = if busy {
            SettingsAction::Confirm(Some(key)).into()
        } else {
            run(upgrade)
        };
        view.card_button_xs(&button_id, text, ButtonVariant::Secondary, None, action)
    };
    let note = if failed {
        let error = status
            .error
            .as_deref()
            .map(str::trim)
            .filter(|error| !error.is_empty())
            .unwrap_or("The update failed.");
        line(error, tokens.danger).with_tooltip(error)
    } else if waiting {
        line("Waiting for idle", tokens.warning)
    } else {
        spacer()
    };
    Some(row().child(note).child(action_button))
}

fn force_update_confirm(view: &View<'_>, worker: &WorkerNodeView) -> Element {
    let tokens = view.tokens;
    let id = &worker.id;
    let threads = threads_on(view.state, id)
        .len()
        .max(worker.telemetry.active_slots);
    let execs = worker.telemetry.running_execs as usize;
    let terminals = worker.telemetry.open_terminals as usize;
    let counted = |count: usize, noun: &str| {
        format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
    };
    let effect = match (threads, execs, terminals) {
        (0, 0, 0) => "Restarts this worker now".to_string(),
        (0, 0, terminals) => format!("Closes {}", counted(terminals, "open terminal")),
        (0, execs, 0) => format!("Interrupts {}", counted(execs, "running check")),
        (0, execs, terminals) => format!(
            "Interrupts {} and closes {}",
            counted(execs, "running check"),
            counted(terminals, "terminal")
        ),
        (threads, _, 0) => format!("Interrupts {}", counted(threads, "running thread")),
        (threads, _, terminals) => format!(
            "Interrupts {} and closes {}",
            counted(threads, "running thread"),
            counted(terminals, "terminal")
        ),
    };
    Element::column(Role::Region)
        .with_test_id(format!("dock-worker-confirm-{id}"))
        .with_label(effect.clone())
        .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
        .child(paragraph(effect, 10.0, tokens.warning, 1.35))
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(6.0)
                        .align(Align::Center)
                        .justify(Justify::End),
                )
                .child(view.card_button_xs(
                    &format!("dock-worker-force-confirm-{id}"),
                    "Force update",
                    ButtonVariant::Danger,
                    None,
                    SettingsAction::UpdateBusyWorker {
                        id: id.clone(),
                        force: true,
                    },
                ))
                .child(view.card_button_xs(
                    &format!("dock-worker-force-cancel-{id}"),
                    "Cancel",
                    ButtonVariant::Secondary,
                    None,
                    SettingsAction::Confirm(None),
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
            Some("This window's process. 100% CPU is one full core."),
            describe(
                sample.and_then(|s| s.renderer.as_ref()),
                previous.and_then(|s| s.renderer.as_ref()),
            ),
        ),
        (
            "GPU process",
            Some("The graphics process shared by all of Roger's windows. 100% CPU is one full core."),
            describe(
                sample.and_then(|s| s.gpu.as_ref()),
                previous.and_then(|s| s.gpu.as_ref()),
            ),
        ),
    ];
    if let Some(sample) = sample {
        rows.push((
            "Acceleration",
            None,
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
                11.0,
                DockAction::TogglePerfReadout.into(),
            )
            .with_tooltip("Hide performance"),
        );
    let panel = Element::column(Role::Region)
        .with_test_id("perf-readout")
        .with_label("Performance")
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::tl(88.0, 18.0))
                .min_w(240.0)
                .padding(Edges::new(6.0, 10.0, 9.0, 10.0))
                .gap(3.0),
        )
        .with_background(tokens.glass_pill_bg)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(header);
    Some(panel.children(rows.into_iter().map(|(name, tip, value)| {
        let mut dt = label(name, 11.0, FontWeight::Regular, tokens.text_secondary)
            .with_style(LayoutStyle::default().shrink(0.0));
        if let Some(tip) = tip {
            dt = dt.with_tooltip(tip);
        }
        let warn = name == "Acceleration" && value.starts_with("Off");
        Element::row(Role::Region)
            .with_label(format!("{name}: {value}"))
            .with_style(LayoutStyle::row().w_full().min_w(0.0).gap(14.0))
            .child(dt)
            .child(spacer())
            .child(
                label(
                    value,
                    11.0,
                    FontWeight::Regular,
                    if warn {
                        tokens.warning
                    } else {
                        tokens.text_primary
                    },
                )
                .ellipsis(),
            )
    })))
}

#[cfg(test)]
mod tests {
    use crate::render_view_with;
    use roger_core::{AccentName, AnchorTo, Size, ThemeMode, UiCommand, ViewMode};
    use roger_kit::Interaction;
    use roger_state::AppState;
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;

    #[test]
    fn compute_popover_renders_demo_worker_load_stages_bars_and_omits_missing_gpu() {
        let state = AppState::demo();
        let bundle = TokenBundle::embedded();
        let tokens = bundle.resolve(ThemeMode::Dark, AccentName::Indigo, 3);
        let engine = FontEngine::new();
        let mut ui = Interaction::default();
        let initial = render_view_with(
            &state,
            &tokens,
            Size::new(1440.0, 960.0),
            ViewMode::Main,
            0.0,
            &ui,
            1,
            &engine,
        );
        ui.command(
            UiCommand::TogglePopover {
                id: super::COMPUTE_POPOVER.to_string(),
                anchor: AnchorTo::Node(super::COMPUTE_STRIP.to_string()),
            },
            &initial,
        );
        let frame = render_view_with(
            &state,
            &tokens,
            Size::new(1440.0, 960.0),
            ViewMode::Main,
            0.0,
            &ui,
            1,
            &engine,
        );

        let mini_stage = frame
            .ui_tree
            .find_by_test_id("dock-worker-stage-worker_mac_mini")
            .expect("mac mini stage");
        assert_eq!(mini_stage.label, "Open");
        assert!(frame
            .ui_tree
            .find_by_test_id("dock-worker-reason-worker_mac_mini")
            .is_none());
        let mini_cpu = frame
            .ui_tree
            .find_by_test_id("dock-worker-bar-worker_mac_mini-cpu")
            .expect("mac mini cpu bar");
        assert!(mini_cpu.label.contains("38% (cap 90%)"));
        let mini_gpu = frame
            .ui_tree
            .find_by_test_id("dock-worker-bar-worker_mac_mini-gpu")
            .expect("mac mini gpu bar");
        assert!(mini_gpu.label.contains("24% (cap 85%)"));
        let mini_ram = frame
            .ui_tree
            .find_by_test_id("dock-worker-bar-worker_mac_mini-ram")
            .expect("mac mini ram bar");
        assert!(mini_ram.label.contains("52% (cap 85%)"));

        let linux_stage = frame
            .ui_tree
            .find_by_test_id("dock-worker-stage-worker_linux_box")
            .expect("linux box stage");
        assert_eq!(linux_stage.label, "Holding");
        let linux_reason = frame
            .ui_tree
            .find_by_test_id("dock-worker-reason-worker_linux_box")
            .expect("linux box reason");
        assert!(linux_reason.label.contains("CPU at 88% (cap 85%)"));
        assert!(frame
            .ui_tree
            .find_by_test_id("dock-worker-bar-worker_linux_box-gpu")
            .is_none());

        let studio_stage = frame
            .ui_tree
            .find_by_test_id("dock-worker-stage-worker_mac_studio")
            .expect("mac studio stage");
        assert_eq!(studio_stage.label, "Pausing");
        let studio_reason = frame
            .ui_tree
            .find_by_test_id("dock-worker-reason-worker_mac_studio")
            .expect("mac studio reason");
        assert!(studio_reason.label.contains("RAM at 89% (cap 85%)"));
        let studio_counts = frame
            .ui_tree
            .find_by_test_id("dock-worker-counts-worker_mac_studio")
            .expect("mac studio counts");
        assert_eq!(studio_counts.label, "1 running · 1 paused");
    }
}
