use crate::main_view::RenderCtx;
use roger_core::{Border, CursorKind, Ease, FontWeight, IconKind, Role, ShellAction, UiAction};
use roger_kit::label;
use roger_layout::{Align, Element, LayoutStyle};

pub fn update_pills(ctx: &RenderCtx<'_>) -> Vec<Element> {
    let app = ctx.state.app_update_pill().map(|update| {
        let icon = if update.busy {
            IconKind::Loader2
        } else if update.is_error {
            IconKind::AlertTriangle
        } else {
            IconKind::Download
        };
        pill(
            ctx,
            Pill {
                id: "app-update-pill",
                name: format!("{}. {}", update.label, update.tooltip),
                label: &update.label,
                tooltip: &update.tooltip,
                icon,
                busy: update.busy,
                error: update.is_error,
                action: ShellAction::RunAppUpdate.into(),
            },
        )
    });
    let agents = ctx.state.agent_update_pill().map(|update| {
        let busy = ctx.state.is_updating_agents();
        pill(
            ctx,
            Pill {
                id: "agent-update-pill",
                name: update.aria_label,
                label: update.label,
                tooltip: &update.tooltip,
                icon: if busy {
                    IconKind::Loader2
                } else {
                    IconKind::ArrowUp
                },
                busy,
                error: false,
                action: ShellAction::UpdateAgents.into(),
            },
        )
    });
    app.into_iter().chain(agents).collect()
}

struct Pill<'a> {
    id: &'a str,
    name: String,
    label: &'a str,
    tooltip: &'a str,
    icon: IconKind,
    busy: bool,
    error: bool,
    action: UiAction,
}

fn pill(ctx: &RenderCtx<'_>, pill: Pill<'_>) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(pill.id) && !pill.busy;
    let focused = ctx.is_focused(pill.id);
    let background = if hovered {
        tokens.bg_surface_hover
    } else {
        tokens.bg_surface
    };
    let (ink, edge) = if pill.error {
        (tokens.danger, tokens.danger)
    } else if hovered || focused {
        (tokens.text_primary, tokens.accent_border)
    } else if pill.busy {
        (tokens.text_primary, tokens.border_medium)
    } else {
        (tokens.text_secondary, tokens.border_subtle)
    };
    let edge = if focused { tokens.focus_ring } else { edge };
    let op_key = format!("update-pill:{}", pill.id);
    let target_op = if hovered || focused || pill.busy || pill.error {
        1.0
    } else {
        0.78
    };
    let op = ctx.ui.motion.value(&op_key, target_op);
    Element::row(Role::Button)
        .with_test_id(pill.id)
        .with_label(pill.name)
        .with_tooltip(pill.tooltip)
        .with_action(pill.action)
        .with_focusable(true)
        .with_disabled(pill.busy)
        .with_cursor(if pill.busy {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_style(
            LayoutStyle::row()
                .h(28.0)
                .px(10.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(background)
        .with_border(Border::new(1.0, edge))
        .with_radius(999.0)
        .with_motion(op_key, target_op, target_op, 100, Ease::Out)
        .with_effects(op, 0.0, 0.0)
        .child(Element::icon(pill.icon, ink, 12.0))
        .child(label(pill.label, 11.0, FontWeight::Medium, ink))
}
