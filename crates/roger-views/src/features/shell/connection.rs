use crate::features::settings::widgets::mix;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Ease, Edges, FontWeight, IconKind, Role, SettingsSection, Shadow,
    ShellAction, UiAction,
};
use roger_kit::{label, paragraph, ButtonVariant};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::features::shell::FirstLoad;
use roger_state::{WorkerAlertSeverity, WorkerMismatchAlert};

const GAP: f32 = 8.0;
const WORKER_ALERT_MOTION_KEY: &str = "worker-alert:expand";
const WORKER_ALERT_MOTION_MS: u32 = 220;
const TRAY_WIDTH: f32 = 56.0;

fn showing(ctx: &RenderCtx<'_>) -> (Option<String>, bool, Option<WorkerMismatchAlert>) {
    let state = ctx.state;
    let error = state.connection_error();
    (
        // why: the stopped banner already says why there is no connection.
        error.filter(|_| state.backend_stopped().is_none()).map(str::to_string),
        state.is_reconnecting(),
        state.worker_mismatch_alert(),
    )
}

pub(super) fn connection_banners(ctx: &RenderCtx<'_>, width: f32) -> Option<Element> {
    let tokens = ctx.tokens;
    let (error, reconnecting, mismatch) = showing(ctx);
    let mut banners = Vec::new();
    if let Some(reason) = ctx.state.backend_stopped() {
        banners.push(
            banner(tokens, tokens.danger, Role::Alert, "backend-stopped", width)
                .with_label(format!("Roger's backend stopped: {reason}"))
                .child(banner_body(
                    IconKind::AlertTriangle,
                    tokens.danger,
                    "Roger's backend stopped",
                    Some(reason.to_string()),
                    tokens,
                ))
                .child(banner_action(
                    ctx,
                    "backend-restart",
                    "Restart",
                    ButtonVariant::Danger,
                    None,
                    ShellAction::RestartBackend.into(),
                )),
        );
    }
    if let Some(message) = error {
        banners.push(
            banner(tokens, tokens.danger, Role::Alert, "connection-error", width)
                .with_label(format!("Connection error: {message}"))
                .child(banner_body(
                    IconKind::AlertTriangle,
                    tokens.danger,
                    "Connection error",
                    Some(message),
                    tokens,
                ))
                .child(retry(ctx, "connection-retry", ButtonVariant::Danger, None)),
        );
    }
    if reconnecting {
        banners.push(
            banner(
                tokens,
                tokens.warning,
                Role::Region,
                "connection-reconnecting",
                width,
            )
            .with_label("Reconnecting to backend…")
            .child(banner_body(
                IconKind::WifiOff,
                tokens.warning,
                "Reconnecting to backend…",
                None,
                tokens,
            ))
            .child(retry(
                ctx,
                "reconnect-retry",
                ButtonVariant::Secondary,
                Some(IconKind::Refresh),
            )),
        );
    }
    if let Some(alert) = mismatch {
        banners.push(worker_alert_view(ctx, alert, width));
    }
    (!banners.is_empty()).then(|| {
        Element::column(Role::Region)
            .with_test_id("connection-banners")
            .with_style(
                LayoutStyle::column()
                    .max_w(width)
                    .gap(GAP)
                    .align(Align::Start)
                    .shrink(0.0),
            )
            .children(banners)
    })
}

fn worker_alert_view(ctx: &RenderCtx<'_>, alert: WorkerMismatchAlert, width: f32) -> Element {
    let tokens = ctx.tokens;
    let (accent, role, btn_variant) = match alert.severity {
        WorkerAlertSeverity::Danger => (tokens.danger, Role::Alert, ButtonVariant::Danger),
        WorkerAlertSeverity::Warning => (tokens.warning, Role::Status, ButtonVariant::Secondary),
    };
    let minimized = ctx.state.worker_alert_minimized();
    let expand_t = ctx
        .ui
        .motion
        .value(WORKER_ALERT_MOTION_KEY, if minimized { 0.0 } else { 1.0 });

    if minimized {
        let hovered = ctx.is_hovered("version-mismatch-tray");
        let focused = ctx.is_focused("version-mismatch-tray");
        let border_color = if focused {
            tokens.focus_ring
        } else {
            accent.with_alpha(if hovered { 0.85 } else { 0.55 })
        };
        let mut style = LayoutStyle::row()
            .h(32.0)
            .px(9.0)
            .gap(6.0)
            .align(Align::Center)
            .justify(Justify::Start)
            .shrink(0.0)
            .clip();
        if expand_t > 0.001 {
            style = style.w((TRAY_WIDTH + (width - TRAY_WIDTH) * expand_t).clamp(TRAY_WIDTH, width));
        }
        let count_text = alert.count.to_string();
        return Element::row(Role::Button)
            .with_test_id("version-mismatch-tray")
            .with_label(format!("Show notification ({}): {}", alert.count, alert.title))
            .with_tooltip(format!("{}: {}", alert.title, alert.detail))
            .with_action(UiAction::from(ShellAction::ExpandWorkerAlert))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(style)
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_elevated
            })
            .with_border(Border::new(1.0, border_color))
            .with_radius(tokens.radius_md)
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 12.0,
                blur: 32.0,
                spread: 0.0,
                color: tokens.shadow_toast,
            })
            .with_motion(
                WORKER_ALERT_MOTION_KEY,
                0.0,
                0.0,
                WORKER_ALERT_MOTION_MS,
                Ease::Out,
            )
            .child(Element::icon(IconKind::AlertTriangle, accent, 14.0))
            .child(
                Element::row(Role::Region)
                    .with_test_id("version-mismatch-tray-count")
                    .with_label(count_text.clone())
                    .with_style(
                        LayoutStyle::row()
                            .h(18.0)
                            .min_w(18.0)
                            .px(5.0)
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .shrink(0.0),
                    )
                    .with_background(accent.with_alpha(0.18))
                    .with_border(Border::new(1.0, accent.with_alpha(0.35)))
                    .with_radius(999.0)
                    .child(label(count_text, 10.5, FontWeight::SemiBold, accent)),
            );
    }

    let anim_w = (TRAY_WIDTH + (width - TRAY_WIDTH) * expand_t).clamp(TRAY_WIDTH, width);
    let min_hovered = ctx.is_hovered("version-mismatch-minimize");
    let minimize_btn = Element::row(Role::Button)
        .with_test_id("version-mismatch-minimize")
        .with_label("Minimize notification")
        .with_tooltip("Minimize notification")
        .with_action(UiAction::from(ShellAction::MinimizeWorkerAlert))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(if min_hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .w(22.0)
                .h(22.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(
            IconKind::Minimize2,
            if min_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
            13.0,
        ));

    let actions = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(4.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        )
        .child(banner_action(
            ctx,
            "version-mismatch-open-workers",
            "Open Workers",
            btn_variant,
            None,
            UiAction::OpenSettings(SettingsSection::Workers),
        ))
        .child(minimize_btn);

    banner(tokens, accent, role, "version-mismatch-banner", anim_w)
        .with_label(format!("{}: {}", alert.title, alert.detail))
        .with_motion(
            WORKER_ALERT_MOTION_KEY,
            0.0,
            1.0,
            WORKER_ALERT_MOTION_MS,
            Ease::Out,
        )
        .with_effects(
            (0.25 + 0.75 * expand_t).clamp(0.0, 1.0),
            (expand_t - 1.0) * 10.0,
            0.0,
        )
        .child(banner_body(
            IconKind::AlertTriangle,
            accent,
            &alert.title,
            Some(alert.detail),
            tokens,
        ))
        .child(actions)
}

fn banner(
    tokens: &roger_core::ResolvedTokens,
    accent: Color,
    role: Role,
    test_id: &str,
    width: f32,
) -> Element {
    Element::row(role)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::row()
                .w(width)
                .padding(Edges::new(8.0, 8.0, 8.0, 10.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, accent.with_alpha(0.55)))
        .with_radius(tokens.radius_md)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 12.0,
            blur: 32.0,
            spread: 0.0,
            color: tokens.shadow_toast,
        })
}

fn banner_body(
    icon: IconKind,
    accent: Color,
    title: &str,
    detail: Option<String>,
    tokens: &roger_core::ResolvedTokens,
) -> Element {
    let mut text = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w(0.0).grow(1.0).min_w(0.0).gap(2.0))
        .child(
            label(title, 12.0, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
        );
    if let Some(detail) = detail {
        text = text.child(paragraph(detail, 12.0, tokens.text_primary, 1.4));
    }
    Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .align(Align::Start),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(Element::icon(icon, accent, 14.0)),
        )
        .child(text)
}

fn retry(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    variant: ButtonVariant,
    icon: Option<IconKind>,
) -> Element {
    banner_action(ctx, test_id, "Retry", variant, icon, ShellAction::Reload.into())
}

fn banner_action(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: &str,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let (bg, fg, border) = match variant {
        ButtonVariant::Danger => (
            if hovered {
                mix(tokens.danger, Color::BLACK, 0.14)
            } else {
                tokens.danger
            },
            Color::WHITE,
            None,
        ),
        _ => (
            if hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            },
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_primary
            },
            Some(if hovered {
                tokens.border_strong
            } else {
                tokens.border_medium
            }),
        ),
    };
    let mut btn = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(text)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(bg)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .h(22.0)
                .px(8.0)
                .gap(4.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        );
    if let Some(edge) = border {
        btn = btn.with_border(Border::new(1.0, edge));
    }
    if let Some(icon) = icon {
        btn = btn.child(Element::icon(icon, fg, 12.0));
    }
    btn.child(label(text, 11.0, FontWeight::Medium, fg))
}

pub fn first_load(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let content = match ctx.state.first_load()? {
        FirstLoad::Waiting => Element::row(Role::Region)
            .with_test_id("orchestrator-loading")
            .with_label("Loading Orchestrator")
            .with_style(LayoutStyle::row().gap(8.0).align(Align::Center))
            .child(Element::icon(IconKind::Loader2, tokens.text_muted, 16.0))
            .child(label(
                "Loading Orchestrator",
                13.0,
                FontWeight::Regular,
                tokens.text_muted,
            )),
        FirstLoad::Failed(message) => Element::column(Role::Alert)
            .with_test_id("orchestrator-load-error")
            .with_label("Couldn’t load Orchestrator")
            .with_style(
                LayoutStyle::column()
                    .w((ctx.viewport.width - 48.0).min(460.0))
                    .padding(Edges::all(16.0))
                    .gap(8.0)
                    .align(Align::Start),
            )
            .with_background(tokens.danger.with_alpha(0.10))
            .with_border(Border::new(1.0, tokens.danger.with_alpha(0.45)))
            .with_radius(10.0)
            .child(label(
                "Couldn’t load Orchestrator",
                13.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(paragraph(message, 12.5, tokens.text_primary, 1.45))
            .child(retry(
                ctx,
                "orchestrator-retry",
                ButtonVariant::Secondary,
                None,
            )),
    };
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .child(content),
    )
}
