use crate::features::settings::widgets::{mix, tone_soft_bg};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontWeight, IconKind, Role, SettingsSection, ShellAction,
    UiAction,
};
use roger_kit::{label, paragraph, ButtonVariant, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::features::shell::FirstLoad;
use roger_state::{WorkerAlertSeverity, WorkerMismatchAlert};

const BANNER_HEIGHT: f32 = 34.0;
const GAP: f32 = 6.0;

fn showing(ctx: &RenderCtx<'_>) -> (Option<String>, bool, Option<WorkerMismatchAlert>) {
    let state = ctx.state;
    (
        state.connection_error().map(str::to_string),
        state.is_reconnecting(),
        state.worker_mismatch_alert(),
    )
}

pub fn banners_height(ctx: &RenderCtx<'_>) -> f32 {
    let (error, reconnecting, mismatch) = showing(ctx);
    let count = usize::from(error.is_some())
        + usize::from(reconnecting)
        + usize::from(mismatch.is_some());
    count as f32 * (BANNER_HEIGHT + GAP)
}

pub fn connection_banners(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let (error, reconnecting, mismatch) = showing(ctx);
    let mut banners = Vec::new();
    if let Some(message) = error {
        banners.push(
            banner(
                tone_soft_bg(Tone::Danger, tokens),
                Role::Alert,
                "connection-error",
                tokens.radius_sm,
            )
            .with_label(format!("Connection error: {message}"))
            .child(Element::icon(IconKind::AlertTriangle, tokens.danger, 14.0))
            .child(label(
                "Connection error:",
                12.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(
                label(message, 12.0, FontWeight::Regular, tokens.text_primary)
                    .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
            )
            .child(retry(ctx, "connection-retry", ButtonVariant::Danger, None)),
        );
    }
    if reconnecting {
        banners.push(
            banner(
                tone_soft_bg(Tone::Warning, tokens),
                Role::Region,
                "connection-reconnecting",
                tokens.radius_sm,
            )
            .with_label("Reconnecting to backend…")
            .child(Element::icon(IconKind::WifiOff, tokens.warning, 14.0))
            .child(
                label(
                    "Reconnecting to backend…",
                    12.0,
                    FontWeight::Regular,
                    tokens.text_primary,
                )
                .with_style(LayoutStyle::default().grow(1.0)),
            )
            .child(retry(
                ctx,
                "reconnect-retry",
                ButtonVariant::Secondary,
                Some(IconKind::Refresh),
            )),
        );
    }
    if let Some(alert) = mismatch {
        let (tone, icon_color, role, btn_variant) = match alert.severity {
            WorkerAlertSeverity::Danger => {
                (Tone::Danger, tokens.danger, Role::Alert, ButtonVariant::Danger)
            }
            WorkerAlertSeverity::Warning => (
                Tone::Warning,
                tokens.warning,
                Role::Status,
                ButtonVariant::Secondary,
            ),
        };
        banners.push(
            banner(
                tone_soft_bg(tone, tokens),
                role,
                "version-mismatch-banner",
                tokens.radius_sm,
            )
            .with_label(format!("{}: {}", alert.title, alert.detail))
            .child(Element::icon(IconKind::AlertTriangle, icon_color, 14.0))
            .child(label(
                alert.title,
                12.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(
                label(alert.detail, 12.0, FontWeight::Regular, tokens.text_primary)
                    .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
            )
            .child(banner_action(
                ctx,
                "version-mismatch-open-workers",
                "Open Workers",
                btn_variant,
                None,
                UiAction::OpenSettings(SettingsSection::Workers),
            )),
        );
    }
    (!banners.is_empty()).then(|| {
        Element::column(Role::Region)
            .with_test_id("connection-banners")
            .with_style(
                LayoutStyle::column()
                    .gap(GAP)
                    .padding(Edges::new(0.0, 6.0, GAP, 6.0))
                    .shrink(0.0),
            )
            .children(banners)
    })
}

fn banner(fill: Color, role: Role, test_id: &str, radius: f32) -> Element {
    Element::row(role)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::row()
                .min_h(BANNER_HEIGHT)
                .padding(Edges::xy(8.0, 6.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(fill)
        .with_radius(radius)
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
