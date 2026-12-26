use crate::main_view::RenderCtx;
use roger_core::{Border, Color, Edges, FontWeight, IconKind, Role, ShellAction};
use roger_kit::{button, label, paragraph, ButtonVariant};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::features::shell::FirstLoad;

const BANNER_HEIGHT: f32 = 40.0;
const GAP: f32 = 6.0;

fn showing(ctx: &RenderCtx<'_>) -> (Option<String>, bool) {
    let state = ctx.state;
    (
        state.connection_error().map(str::to_string),
        state.is_reconnecting(),
    )
}

/// The height the banners take from the stage below them.
pub fn banners_height(ctx: &RenderCtx<'_>) -> f32 {
    let (error, reconnecting) = showing(ctx);
    let count = usize::from(error.is_some()) + usize::from(reconnecting);
    count as f32 * (BANNER_HEIGHT + GAP)
}

pub fn connection_banners(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let (error, reconnecting) = showing(ctx);
    let mut banners = Vec::new();
    if let Some(message) = error {
        banners.push(
            banner(tokens.danger, Role::Alert, "connection-error")
                .with_label(format!("Connection error: {message}"))
                .child(Element::icon(IconKind::AlertTriangle, tokens.danger, 14.0))
                .child(label(
                    "Connection error:",
                    12.5,
                    FontWeight::SemiBold,
                    tokens.text_strong,
                ))
                .child(
                    label(message, 12.5, FontWeight::Regular, tokens.text_primary)
                        .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
                )
                .child(retry(ctx, "connection-retry", ButtonVariant::Danger)),
        );
    }
    if reconnecting {
        banners.push(
            banner(tokens.warning, Role::Region, "connection-reconnecting")
                .with_label("Reconnecting to backend…")
                .child(Element::icon(IconKind::Refresh, tokens.warning, 14.0))
                .child(
                    label(
                        "Reconnecting to backend…",
                        12.5,
                        FontWeight::Medium,
                        tokens.text_primary,
                    )
                    .with_style(LayoutStyle::default().grow(1.0)),
                )
                .child(retry(ctx, "reconnect-retry", ButtonVariant::Secondary)),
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

fn banner(tone: Color, role: Role, test_id: &str) -> Element {
    Element::row(role)
        .with_test_id(test_id)
        .with_style(
            LayoutStyle::row()
                .h(BANNER_HEIGHT)
                .padding(Edges::new(0.0, 6.0, 0.0, 12.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(tone.with_alpha(0.12))
        .with_border(Border::new(1.0, tone.with_alpha(0.45)))
        .with_radius(8.0)
}

fn retry(ctx: &RenderCtx<'_>, test_id: &str, variant: ButtonVariant) -> Element {
    button(
        test_id,
        "Retry",
        variant,
        None,
        ShellAction::Reload.into(),
        ctx.is_hovered(test_id),
        ctx.is_focused(test_id),
        ctx.tokens,
    )
}

/// Stands where the deck goes until the first answer arrives.
pub fn first_load(ctx: &RenderCtx<'_>) -> Option<Element> {
    let tokens = ctx.tokens;
    let content = match ctx.state.first_load()? {
        FirstLoad::Waiting => Element::row(Role::Region)
            .with_test_id("orchestrator-loading")
            .with_label("Loading Orchestrator")
            .with_style(LayoutStyle::row().gap(8.0).align(Align::Center))
            .child(Element::icon(IconKind::Refresh, tokens.text_muted, 16.0))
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
            .child(retry(ctx, "orchestrator-retry", ButtonVariant::Secondary)),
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
