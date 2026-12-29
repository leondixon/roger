use crate::main_view::RenderCtx;
use roger_core::{Border, CursorKind, Ease, FontWeight, IconKind, Role, ShellAction, UiAction};
use roger_kit::label;
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::ProjectCommand;

pub fn update_pills(ctx: &RenderCtx<'_>) -> Vec<Element> {
    let app = ctx.state.app_update_pill().map(|update| {
        let lead = if update.is_error {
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
                lead: vec![lead],
                busy: update.busy,
                error: update.is_error,
                action: ShellAction::RunAppUpdate.into(),
            },
        )
    });
    let agents = ctx.state.agent_update_pill().map(|update| {
        let busy = ctx.state.is_updating_agents();
        let lead: Vec<IconKind> = update
            .brands
            .iter()
            .map(|brand| match brand {
                roger_state::logic::threads::agent_updates::UpdateBrand::Claude => {
                    IconKind::BrandClaude
                }
                roger_state::logic::threads::agent_updates::UpdateBrand::Gemini => {
                    IconKind::BrandGemini
                }
            })
            .collect();
        pill(
            ctx,
            Pill {
                id: "agent-update-pill",
                name: update.aria_label,
                label: update.label,
                tooltip: &update.tooltip,
                lead,
                busy,
                error: false,
                action: ShellAction::UpdateAgents.into(),
            },
        )
    });
    let behind_origin = ctx.state.behind_origin_pill().map(|behind| {
        let label_text = format!("Behind origin by {} · Sync", behind.behind);
        let plural = if behind.behind == 1 { "" } else { "s" };
        let tooltip = format!(
            "{} is {} commit{plural} behind origin. Click to sync.",
            behind.project_name, behind.behind
        );
        pill(
            ctx,
            Pill {
                id: "behind-origin-pill",
                name: format!("{label_text}. {tooltip}"),
                label: &label_text,
                tooltip: &tooltip,
                lead: vec![IconKind::GitBranch],
                busy: behind.busy,
                error: false,
                action: UiAction::run(ProjectCommand::SyncOrigin {
                    project_id: behind.project_id,
                }),
            },
        )
    });
    app.into_iter()
        .chain(agents)
        .chain(behind_origin)
        .collect()
}

struct Pill<'a> {
    id: &'a str,
    name: String,
    label: &'a str,
    tooltip: &'a str,
    lead: Vec<IconKind>,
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
    let tail = if pill.busy {
        IconKind::Loader2
    } else {
        IconKind::ArrowUpCircle
    };
    let mut el = Element::row(Role::Button)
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
                .shrink(0.0)
                .min_w(0.0)
                .max_w_full(),
        )
        .with_background(background)
        .with_border(Border::new(1.0, edge))
        .with_radius(999.0)
        .with_motion(op_key, target_op, target_op, 100, Ease::Out)
        .with_effects(op, 0.0, 0.0);
    if !pill.lead.is_empty() {
        let lead_ink = if pill.error {
            tokens.danger
        } else {
            tokens.text_secondary
        };
        let mut icons = Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(3.0).align(Align::Center).shrink(0.0));
        for icon in pill.lead {
            icons = icons.child(Element::icon(icon, lead_ink, 13.0));
        }
        el = el.child(icons);
    }
    el.child(label(pill.label, 11.0, FontWeight::Medium, ink).ellipsis())
        .child(Element::icon(tail, tokens.accent_text, 13.0))
}
