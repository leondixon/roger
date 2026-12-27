use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, Border, CanvasMode, Color, CursorKind, Ease, FontKind, FontWeight, IconKind, Role,
    Shadow, ShellAction, TextAlign, TextStyle, ToastVariant, UiAction,
};
use roger_kit::{focus_ringed, label};
use roger_layout::{Align, Element, Justify, LayerSpec, LayoutStyle, Placement, Side};
use roger_state::features::shell::{toast_test_id, Toast};

const ANCHORED_WIDTH: f32 = 440.0;
const CORNER_WIDTH: f32 = 380.0;

/// why: above a deck card a floating toast would cover the card's footer buttons, so the deck lays
/// it out under the card instead.
pub fn deck_toasts(ctx: &RenderCtx<'_>) -> Option<Element> {
    let (stack, anchored) = stack(ctx)?;
    (anchored && ctx.state.canvas_mode == CanvasMode::Cards).then(|| {
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().w_full().justify(Justify::Center).shrink(0.0))
            .child(stack)
    })
}

pub fn toast_stack(ctx: &RenderCtx<'_>) -> Option<Element> {
    let (stack, anchored) = stack(ctx)?;
    if anchored && ctx.state.canvas_mode == CanvasMode::Cards {
        return None;
    }
    if anchored {
        let mut layer = LayerSpec::overlay();
        // why: the whole launcher, so a toast never covers what it shows above its field.
        layer.anchor = Some(Anchor::Node("launcher".to_string()));
        layer.placement = Placement {
            side: Side::Top,
            align: Align::Center,
            offset: 10.0,
        };
        return Some(stack.with_layer(layer));
    }
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w(ctx.viewport.width)
                    .h(ctx.viewport.height)
                    .padding(roger_core::Edges::new(0.0, 16.0, 96.0, 0.0))
                    .align(Align::End)
                    .justify(Justify::End),
            )
            .with_layer(LayerSpec::overlay())
            .child(stack),
    )
}

fn stack(ctx: &RenderCtx<'_>) -> Option<(Element, bool)> {
    let state = ctx.state;
    let toasts = &state.features.shell.toasts;
    if toasts.is_empty() {
        return None;
    }
    let anchored = state.inspector_task_id.is_none()
        && !state.settings_open
        && !state.setup_open
        && state.features.shell.search.is_none()
        && state.features.shell.project_editor.is_none()
        && state.features.shell.lightbox.is_none();
    let room = ctx.viewport.width - 32.0;
    let width = room.min(if anchored {
        ANCHORED_WIDTH
    } else {
        CORNER_WIDTH
    });
    let align = if anchored { Align::Center } else { Align::End };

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
                .with_style(LayoutStyle::column().gap(8.0).align(align))
                .children(cards)
        })
    };
    let stack = Element::column(Role::Region)
        .with_test_id("toast-stack")
        .with_style(LayoutStyle::column().w(width).gap(8.0).align(align))
        .children(region(false))
        .children(region(true));
    Some((stack, anchored))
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
        .with_effects(shown, 0.0, (1.0 - shown) * 6.0)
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
        card = card.child(focus_ringed(btn, ctx.is_focused(&action_id), tokens));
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
    card.child(focus_ringed(dismiss, ctx.is_focused(&dismiss_id), tokens))
}
