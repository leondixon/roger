use crate::main_view::RenderCtx;
use roger_core::{
    Border, CanvasMode, Color, CursorKind, Ease, Edges, FontKind, FontWeight, IconKind, Role,
    Shadow, ShellAction, TextAlign, TextStyle, ToastVariant, UiAction,
};
use roger_kit::label;
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle};
use roger_state::features::shell::{toast_test_id, Toast};

const OVERLAY_WIDTH: f32 = 380.0;
const TITLEBAR_HEIGHT: f32 = 44.0;
const STAGE_MARGIN: f32 = 6.0;
const EDGE_INSET: f32 = 16.0;
const TOP_GAP: f32 = 12.0;

pub fn notification_overlay(ctx: &RenderCtx<'_>) -> Option<Element> {
    let inspector_open = ctx.state.inspector_open();
    let left = if inspector_open {
        EDGE_INSET
    } else {
        STAGE_MARGIN + EDGE_INSET
    };
    let top = if !inspector_open
        && ctx.state.canvas_mode == CanvasMode::Orbit25
        && ctx.state.first_load().is_none()
    {
        let bar_top = if ctx.viewport.width <= 720.0 {
            46.0
        } else {
            12.0
        };
        TITLEBAR_HEIGHT + bar_top + 28.0 + 10.0
    } else {
        TITLEBAR_HEIGHT + TOP_GAP
    };
    let width = (ctx.viewport.width - left - EDGE_INSET).clamp(200.0, OVERLAY_WIDTH);

    let connection = super::connection::connection_banners(ctx, width);
    let trust = super::trust_banner::trust_banner(ctx, width);
    let toasts = toast_stack(ctx, width);
    if connection.is_none() && trust.is_none() && toasts.is_none() {
        return None;
    }

    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w(ctx.viewport.width)
                    .h(ctx.viewport.height)
                    .padding(Edges::new(top, EDGE_INSET, EDGE_INSET, left))
                    .align(Align::Start)
                    .justify(Justify::Start),
            )
            .with_layer(LayerSpec::overlay())
            .child(
                Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .max_w(width)
                            .gap(8.0)
                            .align(Align::Start),
                    )
                    .children(connection)
                    .children(trust)
                    .children(toasts),
            ),
    )
}

fn toast_stack(ctx: &RenderCtx<'_>, width: f32) -> Option<Element> {
    let toasts = &ctx.state.features.shell.toasts;
    if toasts.is_empty() {
        return None;
    }

    let region = |errors: bool| {
        let (role, id, name) = if errors {
            (Role::Alert, "toast-errors", "Error notifications")
        } else {
            (Role::Region, "toast-notices", "Notifications")
        };
        let cards: Vec<Element> = toasts
            .iter()
            .filter(|toast| (toast.variant == ToastVariant::Error) == errors)
            .map(|toast| card(ctx, toast, width))
            .collect();
        (!cards.is_empty()).then(|| {
            Element::column(role)
                .with_test_id(id)
                .with_label(name)
                .with_style(LayoutStyle::column().gap(8.0).align(Align::Start))
                .children(cards)
        })
    };
    Some(
        Element::column(Role::Region)
            .with_test_id("toast-stack")
            .with_style(
                LayoutStyle::column()
                    .max_w(width)
                    .gap(8.0)
                    .align(Align::Start),
            )
            .children(region(false))
            .children(region(true)),
    )
}

fn card(ctx: &RenderCtx<'_>, toast: &Toast, width: f32) -> Element {
    let tokens = ctx.tokens;
    let id = toast_test_id(toast.id);
    let (name, icon, color) = match toast.variant {
        ToastVariant::Info => ("Notice", IconKind::Info, tokens.accent_text),
        ToastVariant::Success => ("Success", IconKind::CircleCheck, tokens.success),
        ToastVariant::Warning => ("Warning", IconKind::AlertTriangle, tokens.warning),
        ToastVariant::Error => ("Error", IconKind::CircleAlert, tokens.danger),
    };
    let key = format!("toast:{}", toast.id);
    let shown = ctx.ui.motion.value(&key, 0.0);
    let mut card = Element::row(Role::Region)
        .with_label(name)
        .with_style(
            LayoutStyle::row()
                .max_w(width)
                .padding(roger_core::Edges::new(7.0, 6.0, 7.0, 12.0))
                .gap(8.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_radius(tokens.radius_md)
        .with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 12.0,
            blur: 32.0,
            spread: 0.0,
            color: tokens.shadow_toast,
        })
        .with_motion(key, 0.0, 1.0, 180, Ease::Out)
        .with_effects(shown, 0.0, (shown - 1.0) * 6.0)
        .child(Element::icon(icon, color, 15.0))
        .child(
            Element::text(
                toast.message.clone(),
                TextStyle {
                    font: FontKind::Sans,
                    size: 13.0,
                    weight: FontWeight::Medium,
                    line_height: 1.4,
                    color: tokens.text_strong,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_test_id(format!("{id}-message"))
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        )
        .with_test_id(id.clone());
    if let Some(action) = &toast.action {
        let action_id = format!("{id}-action");
        let hovered = ctx.is_hovered(&action_id);
        let btn = Element::row(Role::Button)
            .with_test_id(&action_id)
            .with_label(action.label.clone())
            .with_action(ShellAction::RunToastAction(toast.id).into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_background(if hovered {
                tokens.bg_surface_active
            } else {
                tokens.bg_surface_hover
            })
            .with_border(Border::new(
                1.0,
                if hovered {
                    tokens.border_strong
                } else {
                    tokens.border_medium
                },
            ))
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .h(22.0)
                    .px(8.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(label(
                action.label.clone(),
                11.0,
                FontWeight::Medium,
                if hovered {
                    tokens.text_strong
                } else {
                    tokens.text_primary
                },
            ));
        card = card.child(btn);
    }
    let dismiss_id = format!("{id}-dismiss");
    let dismiss_hovered = ctx.is_hovered(&dismiss_id);
    let dismiss = Element::row(Role::Button)
        .with_test_id(&dismiss_id)
        .with_label("Dismiss notification")
        .with_action(UiAction::from(ShellAction::DismissToast(toast.id)))
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_background(if dismiss_hovered {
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
            IconKind::X,
            if dismiss_hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
            13.0,
        ));
    card.child(dismiss)
}
