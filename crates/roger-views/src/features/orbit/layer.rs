use super::scene::{reply_card, OrbitSceneData};
use super::ORBIT_TURN;
use crate::main_view::RenderCtx;
use roger_core::orbit::OrbitBotEffect;
use roger_core::{
    compute_orbit_scene, Border, CardsAction, Color, CursorKind, Ease, Edges, FontKind, FontWeight,
    IconKind, PaintCommand, Rect, Role, Shadow, TextAlign, TextStyle, ThemeMode, UiAction,
};
use roger_kit::label;
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};

fn shadowed_orbit_text(
    text: String,
    style: TextStyle,
    shadow_color: Color,
    truncate: bool,
) -> Element {
    let mut cmds = Vec::with_capacity(9);
    let passes: [(f32, f32, f32); 9] = [
        (-2.0, 0.0, 0.34),
        (2.0, 0.0, 0.34),
        (0.0, -2.0, 0.34),
        (0.0, 2.0, 0.42),
        (-1.0, -1.0, 0.65),
        (1.0, -1.0, 0.65),
        (-1.0, 1.0, 0.72),
        (1.0, 1.0, 0.72),
        (0.0, 1.0, 0.85),
    ];
    for (dx, dy, alpha) in passes {
        let mut s = style.clone();
        s.color = shadow_color.with_alpha(alpha);
        cmds.push(PaintCommand::Text {
            bounds: Rect::new(dx, dy, 240.0, 22.0),
            text: text.clone(),
            style: s,
        });
    }
    let row_style = if truncate {
        LayoutStyle::row()
            .align(Align::Center)
            .min_w(0.0)
            .max_w_full()
            .shrink(1.0)
            .clip()
    } else {
        LayoutStyle::row().align(Align::Center).shrink(0.0)
    };
    let text_el = if truncate {
        Element::text(text, style).ellipsis()
    } else {
        Element::text(text, style)
    };
    Element::row(Role::Region)
        .with_style(row_style)
        .child(
            Element::drawing(cmds)
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
        )
        .child(text_el)
}

fn orbit_planet_label_row(
    ctx: &RenderCtx<'_>,
    idx: usize,
    p: &roger_core::OrbitPlanetGeom,
    name: &str,
    count: usize,
) -> Option<Element> {
    let tokens = ctx.tokens;
    let name_key = format!("orbit-pn-{idx}");
    let target_op = if p.dim > 0.5 { 0.0 } else { 1.0 };
    let name_op = ctx.ui.motion.value(&name_key, target_op);
    if name_op <= 0.01 && target_op <= 0.01 {
        return None;
    }
    let hit_size = (p.radius_px * 2.0 + 8.0).max(28.0).round();
    let label_w = 240.0;
    let lx = p.x - label_w * 0.5;
    let ly = p.y + hit_size * 0.5;
    let name_style = TextStyle {
        font: FontKind::Sans,
        size: 11.0,
        weight: FontWeight::SemiBold,
        line_height: 1.35,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: false,
    };
    let count_style = TextStyle {
        font: FontKind::Mono,
        size: 11.0,
        weight: FontWeight::Medium,
        line_height: 1.35,
        color: tokens.text_secondary,
        align: TextAlign::Left,
        wrap: false,
    };
    let name_el = shadowed_orbit_text(name.to_string(), name_style, tokens.bg_chat, true);
    let count_el = shadowed_orbit_text(format!("{count}"), count_style, tokens.bg_chat, false);
    let content = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .px(6.0)
                .py(2.0)
                .align(Align::Center)
                .gap(5.0)
                .min_w(0.0)
                .max_w(label_w)
                .clip(),
        )
        .child(name_el)
        .child(count_el);
    Some(
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .absolute(Rect::new(lx, ly, label_w, 22.0))
                    .align(Align::Center)
                    .justify(Justify::Center),
            )
            .with_motion(name_key, target_op, target_op, 100, Ease::Out)
            .with_effects(name_op, 0.0, 0.0)
            .child(content),
    )
}

pub(super) fn build_orbit_planet_labels(
    ctx: &RenderCtx<'_>,
    stage_bounds: Rect,
    data: &OrbitSceneData,
) -> Element {
    let scene = compute_orbit_scene(stage_bounds, ctx.time_sec, &data.params);
    let mut layer = Element::container(Role::Region)
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));
    for (i, p) in scene.planets.iter().enumerate() {
        let (name, count) = data
            .planets
            .get(i)
            .map(|pm| (pm.name.as_str(), pm.thread_count))
            .unwrap_or(("Workspace", 0));
        if let Some(name_row) = orbit_planet_label_row(ctx, i, p, name, count) {
            layer = layer.child(name_row);
        }
    }
    layer
}

pub(super) fn build_orbit_interactive_layer(
    ctx: &RenderCtx<'_>,
    stage_bounds: Rect,
    data: &OrbitSceneData,
) -> Element {
    let tokens = ctx.tokens;
    let params = &data.params;
    let scene = compute_orbit_scene(stage_bounds, ctx.time_sec, params);

    let any_overlay_open = ctx.state.settings_open
        || ctx.state.setup_open
        || ctx.state.inspector_open()
        || ctx.state.repos_popover_open
        || ctx.state.repo_popover_open
        || ctx.state.action_in_repo_menu_open
        || ctx.state.audit_target_repo_menu_open
        || ctx.state.perf_popover_open
        || ctx.ui.popovers.has_open();
    let show_hover_tip = !ctx
        .hovered_test_id
        .is_some_and(|tid| tid.starts_with("orbit-card-"));

    let mut layer = Element::container(Role::Region)
        .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill()));

    for (i, p) in scene.planets.iter().enumerate() {
        let hit_size = (p.radius_px * 2.0 + 8.0).max(28.0).round();
        let hx = (p.x - hit_size * 0.5).clamp(4.0, (stage_bounds.width - hit_size - 4.0).max(4.0));
        let hy = (p.y - hit_size * 0.5).clamp(4.0, (stage_bounds.height - hit_size - 4.0).max(4.0));
        let (name, count) = data
            .planets
            .get(i)
            .map(|pm| (pm.name.as_str(), pm.thread_count))
            .unwrap_or(("Workspace", 0));
        let thread_word = if count == 1 { "thread" } else { "threads" };
        let planet_tid = format!("orbit-planet-{i}");

        let planet_hit = Element::container(Role::Button)
            .with_test_id(planet_tid)
            .with_label(format!("{name}, {count} {thread_word}"))
            .with_selected(p.focused)
            .with_action(UiAction::FocusOrbitPlanet(Some(i)))
            .draggable(ORBIT_TURN)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::default().absolute(Rect::new(hx, hy, hit_size, hit_size)));
        layer = layer.child(planet_hit);

        if let Some(name_row) = orbit_planet_label_row(ctx, i, p, name, count) {
            layer = layer.child(name_row);
        }
    }

    if let Some(index) = reply_card(ctx.deck_cards()).filter(|_| params.has_reply) {
        let size = (84.0 * scene.stage.unit).max(28.0);
        let (x, y) = (scene.stage.center_x, scene.stage.center_y);
        let roger = Element::container(Role::Button)
            .with_test_id("orbit-roger")
            .with_label("Roger replied. Open the reply")
            .with_action(CardsAction::OpenDeckCard(index).into())
            .draggable(ORBIT_TURN)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::default().absolute(Rect::new(
                x - size * 0.5,
                y - size * 0.5,
                size,
                size,
            )));
        layer = layer.child(roger);
    }

    let mut hovered_tooltip: Option<Element> = None;

    for b in &scene.bots {
        if b.tucked {
            continue;
        }
        let flying_home = matches!(params.bots[b.input_idx].effect, OrbitBotEffect::Leaving(_));
        let Some(meta) = data.bots.get(b.input_idx).filter(|_| !flying_home) else {
            continue;
        };
        let bot_tid = format!("orbit-bot-{}", meta.task_id);
        let hit = b.hit_size;
        let bx = (b.x - hit * 0.5).clamp(4.0, (stage_bounds.width - hit - 4.0).max(4.0));
        let by = (b.y - hit * 0.5).clamp(4.0, (stage_bounds.height - hit - 4.0).max(4.0));

        let bot_hit = Element::container(Role::Button)
            .with_test_id(bot_tid.clone())
            .draggable(ORBIT_TURN)
            .on_shift_click(roger_core::DockAction::Attach(meta.task_id.clone()).into())
            .with_label(format!(
                "{}, {}, {}",
                meta.bot_name, meta.title, meta.status_label
            ))
            .with_selected(b.selected)
            .with_action(UiAction::OpenOrbitBot(meta.task_id.clone()))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(LayoutStyle::default().absolute(Rect::new(bx, by, hit, hit)));
        layer = layer.child(bot_hit);

        if b.hovered && show_hover_tip && !any_overlay_open {
            let subtitle = format!("{} · {}", meta.bot_name, meta.status_label);
            let tip_bg = tokens.glass_pill_bg;
            let tip = Element::column(Role::Tooltip)
                .with_test_id("orbit-bot-tooltip")
                .with_label(meta.title.clone())
                .with_layer(roger_layout::LayerSpec {
                    kind: roger_core::LayerKind::Tooltip,
                    anchor: Some(roger_core::Anchor::Node(bot_tid)),
                    placement: roger_layout::Placement {
                        side: roger_layout::Side::Bottom,
                        align: Align::Center,
                        offset: 8.0,
                    },
                    dismiss: None,
                    takes_focus: false,
                    autofocus: None,
                    inert: true,
                })
                .with_style(
                    LayoutStyle::column()
                        .max_w(230.0)
                        .padding(Edges::xy(10.0, 6.0))
                        .gap(2.0),
                )
                .with_background(tip_bg)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(8.0)
                .with_shadow(Shadow {
                    offset_x: 0.0,
                    offset_y: 10.0,
                    blur: 28.0,
                    spread: 0.0,
                    color: tokens.shadow_pop,
                })
                .child(Element::text(
                    meta.title.clone(),
                    TextStyle {
                        font: FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::SemiBold,
                        line_height: 1.35,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                ))
                .child(
                    label(
                        subtitle,
                        11.0,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    )
                    .ellipsis(),
                );
            hovered_tooltip = Some(tip);
        }
    }

    if let Some(tip) = hovered_tooltip {
        layer = layer.child(tip);
    }

    if ctx.state.orbit_focused_planet.is_some() {
        let hovered = ctx.is_hovered("orbit-whole-system");
        let whole_bg = if hovered {
            match tokens.theme {
                ThemeMode::Dark => Color::rgba(30.0 / 255.0, 32.0 / 255.0, 38.0 / 255.0, 0.96),
                ThemeMode::Light => Color::rgba(244.0 / 255.0, 245.0 / 255.0, 247.0 / 255.0, 0.98),
            }
        } else {
            tokens.glass_pill_bg
        };
        let whole_fg = if hovered {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let whole_btn = Element::row(Role::Button)
            .with_test_id("orbit-whole-system")
            .with_label("Whole system")
            .with_action(UiAction::FocusOrbitPlanet(None))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .pos_absolute(AbsoluteInset::tl(50.0, 18.0))
                    .h(28.0)
                    .px(11.0)
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(whole_bg)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(999.0)
            .child(Element::icon(IconKind::Minimize2, whole_fg, 11.0))
            .child(label("Whole system", 11.0, FontWeight::Medium, whole_fg));
        layer = layer.child(whole_btn);
    }

    layer
}
