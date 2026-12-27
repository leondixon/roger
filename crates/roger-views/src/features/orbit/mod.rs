mod layer;
mod scene;
mod toolbar;

use crate::main_view::RenderCtx;
use roger_core::{CanvasMode, CanvasStyle, CursorKind, Rect, ThemeMode, UiAction};
use roger_layout::{AbsoluteInset, Element, LayoutStyle};

pub(crate) use toolbar::build_orbit_style_popover;

// why: nothing accepts this payload, so letting go of a drag can never act on anything.
pub(super) const ORBIT_TURN: &str = "orbit-turn";

pub(crate) fn is_quiet_light(ctx: &RenderCtx<'_>) -> bool {
    ctx.state.canvas_mode == CanvasMode::Orbit25
        && ctx.state.canvas_style == CanvasStyle::Orbit25Light
}

pub(crate) fn build_orbit_stage(ctx: &RenderCtx<'_>, plain: bool) -> Vec<Element> {
    let mut elements = Vec::new();
    let is_quiet_light = ctx.state.canvas_style == CanvasStyle::Orbit25Light;
    let orbit_dark = ctx.tokens.theme == ThemeMode::Dark;
    let stage_bounds = Rect::new(
        0.0,
        0.0,
        (ctx.viewport.width - 12.0).max(320.0),
        (ctx.viewport.height - 50.0 - crate::features::shell::banners_height(ctx)).max(240.0),
    );
    if !plain {
        let orbit_data = scene::build_orbit_scene_data(ctx, false, is_quiet_light);
        let mut orbit_canvas = Element::orbit25_with_scene(
            ctx.time_sec,
            ctx.state.running_orbit_count() as u32,
            orbit_dark,
            ctx.tokens.accent_color,
            orbit_data.params.clone(),
        )
        .with_test_id("orbit-ambient")
        .with_label("Orbit 2.5D")
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::new(
            Some(1.0),
            Some(1.0),
            Some(1.0),
            Some(1.0),
        )));
        orbit_canvas = scene::with_orbit_motions(ctx, orbit_canvas, &orbit_data.motions)
            .draggable(ORBIT_TURN)
            .with_cursor(CursorKind::Grab);
        if ctx.state.orbit_focused_planet.is_some() {
            orbit_canvas = orbit_canvas.with_action(UiAction::FocusOrbitPlanet(None));
        }
        elements.push(orbit_canvas);
        elements.push(layer::build_orbit_interactive_layer(
            ctx,
            stage_bounds,
            &orbit_data,
        ));
    }
    elements.push(toolbar::build_orbit_toolbar(ctx));
    if let Some(strip) = toolbar::build_orbit_card_strip(ctx) {
        elements.push(strip);
    }
    elements
}

pub(crate) fn build_orbit_backdrop(ctx: &RenderCtx<'_>, plain: bool) -> Vec<Element> {
    let orbit_style = matches!(
        ctx.state.canvas_style,
        CanvasStyle::Orbit25 | CanvasStyle::Orbit25Light
    );
    if !orbit_style || plain {
        return Vec::new();
    }
    let is_quiet_light = ctx.state.canvas_style == CanvasStyle::Orbit25Light;
    let orbit_dark = ctx.tokens.theme == ThemeMode::Dark;
    let stage_bounds = Rect::new(
        0.0,
        0.0,
        (ctx.viewport.width - 12.0).max(320.0),
        (ctx.viewport.height - 50.0 - crate::features::shell::banners_height(ctx)).max(240.0),
    );
    let orbit_data = scene::build_orbit_scene_data(ctx, true, is_quiet_light);
    let mut orbit_canvas = Element::orbit25_with_scene(
        ctx.time_sec,
        ctx.state.running_orbit_count() as u32,
        orbit_dark,
        ctx.tokens.accent_color,
        orbit_data.params.clone(),
    )
    .with_test_id("orbit-ambient")
    .with_label("Orbit 2.5D")
    .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::new(
        Some(1.0),
        Some(1.0),
        Some(1.0),
        Some(1.0),
    )));
    orbit_canvas = scene::with_orbit_motions(ctx, orbit_canvas, &orbit_data.motions);
    vec![
        orbit_canvas,
        layer::build_orbit_planet_labels(ctx, stage_bounds, &orbit_data),
    ]
}
