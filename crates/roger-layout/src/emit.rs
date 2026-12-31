use crate::editor;
use crate::element::{is_layer, Element, ElementKind};
use crate::floating;
use crate::interact::ScrollSpec;
use crate::solve::{layout_tree, LayoutNode, LeafMeasure};
use crate::text::{cut_rich_to_lines, cut_rich_to_width, cut_to_lines, cut_to_width};
use roger_core::{
    occluders_after, Anchor, Color, CornerRadii, CursorKind, Edges, EscapeStop, FocusGroup,
    FocusStop, FrameInteraction, FrameOutput, GestureRegion, HitRegion, LayerKind, LayerRegion,
    LiveCommand, LiveMotion, NodeId, NodeSpan, PaintCommand, PaintList, Point, PressGuard, Rect, RichText, Role, RowWindow,
    ScrollRegion, SemanticNode, Size, TextMeasurer, TextNode, TextRegion, Transform, UiTree,
    WebSurface,
};
use std::collections::HashMap;
use std::sync::Arc;

const THUMB_WIDTH: f32 = 6.0;
const THUMB_MIN: f32 = 24.0;

struct DeferredLayer<'a> {
    element: &'a Element,
    parent_node: usize,
    parent_layer: Option<usize>,
}

struct EmitContext<'a> {
    measurer: &'a dyn TextMeasurer,
    interaction: FrameInteraction,
    deferred: std::collections::VecDeque<DeferredLayer<'a>>,
    layer: Option<usize>,
    next_id: u64,
    paint_list: PaintList,
    ui_nodes: Vec<SemanticNode>,
    hit_regions: Vec<HitRegion>,
    web_surfaces: Vec<(usize, WebSurface)>,
    hovers: HashMap<String, u32>,
    live: Vec<(usize, LiveMotion, f32)>,
}

pub fn compute_frame(root: &Element, viewport: Size, measurer: &dyn TextMeasurer) -> FrameOutput {
    let (tree, root_node) = layout_tree(root, viewport, None, None, measurer);
    let mut ctx = EmitContext {
        measurer,
        interaction: FrameInteraction::default(),
        deferred: std::collections::VecDeque::new(),
        layer: None,
        next_id: 1,
        paint_list: PaintList::default(),
        ui_nodes: Vec::new(),
        hit_regions: Vec::new(),
        web_surfaces: Vec::new(),
        hovers: HashMap::new(),
        live: Vec::new(),
    };

    let root_id = walk_and_emit(
        &tree,
        root,
        &root_node,
        0.0,
        0.0,
        None,
        Transform::IDENTITY,
        &mut ctx,
    );
    // why: layers are laid out after everything else so they escape clipping, paint on top, and
    // can read the final position of their anchor.
    while let Some(deferred) = ctx.deferred.pop_front() {
        emit_layer(deferred, viewport, &mut ctx);
    }

    for (command, motion, _) in &ctx.live {
        ctx.interaction.live.push(LiveCommand {
            command: *command,
            motion: *motion,
            resting: ctx.paint_list.commands[*command].clone(),
        });
    }
    let live_at = ctx.live.first().map(|(_, _, now)| *now);

    let web_surfaces = ctx
        .web_surfaces
        .into_iter()
        .map(|(painted_before, surface)| WebSurface {
            occluders: occluders_after(
                &ctx.paint_list.commands,
                painted_before,
                surface.visible_rect(viewport),
            ),
            ..surface
        })
        .collect();

    let mut frame = FrameOutput {
        paint_list: ctx.paint_list,
        ui_tree: UiTree {
            root: root_id,
            nodes: ctx.ui_nodes,
        },
        hit_regions: ctx.hit_regions,
        interaction: ctx.interaction,
        web_surfaces,
    };
    if let Some(now) = live_at {
        frame.repaint_live(now);
    }
    frame
}

#[expect(clippy::too_many_arguments, reason = "flat render/layout parameter list")]
fn walk_and_emit<'a>(
    tree: &taffy::TaffyTree<LeafMeasure<'a>>,
    element: &'a Element,
    layout_node: &LayoutNode,
    origin_x: f32,
    origin_y: f32,
    active_clip: Option<Rect>,
    to_screen: Transform,
    ctx: &mut EmitContext<'a>,
) -> NodeId {
    let layout = tree
        .layout(layout_node.taffy_id)
        .expect("layout exists for built node");
    let interact = element.interact.as_deref();
    let effects = interact.and_then(|i| i.effects);
    let bounds = Rect::new(
        origin_x + layout.location.x + effects.map_or(0.0, |e| e.dx),
        origin_y + layout.location.y + effects.map_or(0.0, |e| e.dy),
        layout.size.width,
        layout.size.height,
    );
    let screen_bounds = to_screen.apply_rect(bounds);
    let border_w = element.border.map_or(0.0, |b| b.width.max(0.0));
    let content_bounds = bounds.inset(Edges::new(
        element.style.padding.top + border_w,
        element.style.padding.right + border_w,
        element.style.padding.bottom + border_w,
        element.style.padding.left + border_w,
    ));

    let node_id = NodeId(ctx.next_id);
    ctx.next_id += 1;
    let first_command = ctx.paint_list.commands.len();

    let node_idx = ctx.ui_nodes.len();
    ctx.ui_nodes.push(SemanticNode {
        id: node_id,
        test_id: element.test_id.clone(),
        role: element.role,
        label: element.label.clone(),
        value: element.value.clone(),
        bounds: screen_bounds,
        focused: element.focused,
        selected: element.selected,
        disabled: element.disabled,
        checked: element.checked,
        children: Vec::new(),
    });

    let selectable = matches!(&element.kind, ElementKind::RichText { select: Some(_), .. });
    let gestures = interact.and_then(|i| i.gestures.as_ref());
    let scroll = interact.and_then(|i| i.scroll.as_ref());
    let text_region = interact.and_then(|i| i.text_region.as_ref());
    if element.focusable && !element.disabled {
        if let Some(id) = &element.test_id {
            if interact.is_some_and(|i| i.key_capture) {
                ctx.interaction.key_captures.push(id.clone());
            }
            ctx.interaction.stops.push(FocusStop {
                id: id.clone(),
                node: node_id,
                role: element.role,
                bounds: screen_bounds,
                clip: active_clip,
                radii: element.radii,
                action: element.action.clone(),
            });
        }
    }
    if let Some(action) = interact.and_then(|i| i.escape.clone()) {
        ctx.interaction.escapes.push(EscapeStop {
            node: node_id,
            action,
        });
    }
    if let Some(i) = interact {
        ctx.interaction.motions.extend(i.motions.iter().cloned());
    }

    if element.action.is_some()
        || element.focusable
        || element.test_id.is_some()
        || gestures.is_some()
        || scroll.is_some()
        || selectable
        || text_region.is_some()
    {
        let hit_bounds = match active_clip {
            Some(clip) => screen_bounds.intersect(clip),
            None => screen_bounds,
        };
        if hit_bounds.width > 0.0 && hit_bounds.height > 0.0 {
            ctx.hit_regions.push(HitRegion {
                node_id,
                test_id: element.test_id.clone(),
                bounds: hit_bounds,
                action: if element.disabled {
                    None
                } else {
                    element.action.clone()
                },
                cmd_action: None,
                focusable: element.focusable && !element.disabled,
                cursor: element.cursor,
            });
        }
    }

    if element.background.is_some() || element.border.is_some() || element.shadow.is_some() {
        ctx.paint_list.push(PaintCommand::Rect {
            bounds,
            radii: element.radii,
            fill: element.background.unwrap_or(Color::TRANSPARENT),
            border: element.border,
            shadow: element.shadow,
        });
    }

    let child_clip = if element.style.overflow_clip {
        let clip_rect = match active_clip {
            Some(existing) => existing.intersect(screen_bounds),
            None => screen_bounds,
        };
        ctx.paint_list.push(PaintCommand::PushClip {
            bounds: if to_screen == Transform::IDENTITY {
                clip_rect
            } else {
                bounds
            },
        });
        Some(clip_rect)
    } else {
        active_clip
    };

    let mut shown_rich: Option<Arc<RichText>> = None;
    match &element.kind {
        ElementKind::Box | ElementKind::Web { .. } => {}
        ElementKind::Editor(spec) => {
            ctx.paint_list.push(PaintCommand::PushClip { bounds: content_bounds });
            let id = element.test_id.as_deref().unwrap_or_default();
            let region = editor::emit(
                spec,
                id,
                node_id,
                content_bounds,
                ctx.measurer,
                &mut ctx.paint_list,
            );
            ctx.paint_list.push(PaintCommand::PopClip);
            ctx.interaction.editors.push(region);
        }
        ElementKind::Text { text, style } => {
            let visible = active_clip.is_none_or(|clip| {
                let on_screen = to_screen.apply_rect(content_bounds);
                clip.bottom() > on_screen.y && on_screen.bottom() > clip.y
            });
            if visible {
                let shown = if let Some(max_lines) = element.style.max_lines {
                    cut_to_lines(text, style, content_bounds.width, max_lines, ctx.measurer)
                } else if element.style.ellipsis {
                    cut_to_width(text, style, content_bounds.width, ctx.measurer)
                } else {
                    text.clone()
                };
                ctx.paint_list.push(PaintCommand::Text {
                    bounds: content_bounds,
                    text: shown,
                    style: style.clone(),
                });
            }
        }
        ElementKind::RichText { text, select } => {
            let shown = if let Some(max_lines) = element.style.max_lines {
                cut_rich_to_lines(text, content_bounds.width, max_lines, ctx.measurer)
            } else if element.style.ellipsis {
                cut_rich_to_width(text, content_bounds.width, ctx.measurer)
            } else {
                Arc::clone(text)
            };
            ctx.paint_list.push(PaintCommand::RichText {
                bounds: content_bounds,
                text: Arc::clone(&shown),
                select: select.clone(),
            });
            shown_rich = Some(shown);
        }
        ElementKind::Image { source, fit, .. } => {
            ctx.paint_list.push(PaintCommand::Image {
                bounds: content_bounds,
                source: source.clone(),
                fit: *fit,
                radii: element.radii,
            });
        }
        ElementKind::Drawing { commands } => {
            let place = Transform::new(content_bounds.x, content_bounds.y, 1.0);
            ctx.paint_list.push(PaintCommand::PushTransform(place));
            ctx.paint_list.commands.extend(commands.iter().cloned());
            ctx.paint_list.push(PaintCommand::PopTransform);
        }
        ElementKind::Icon {
            icon,
            color,
            rotation,
            ..
        } => {
            let visible = active_clip.is_none_or(|clip| {
                let on_screen = to_screen.apply_rect(content_bounds);
                clip.bottom() > on_screen.y
                    && on_screen.bottom() > clip.y
                    && clip.right() > on_screen.x
                    && on_screen.right() > clip.x
            });
            if visible && color.a > 0.0 {
                ctx.paint_list.push(PaintCommand::Icon {
                    bounds: content_bounds,
                    icon: *icon,
                    color: *color,
                    rotation: *rotation,
                });
            }
        }
        ElementKind::PixelArt { sprite, .. } => {
            ctx.paint_list.push(PaintCommand::PixelArt {
                bounds: content_bounds,
                sprite: *sprite,
            });
        }
        ElementKind::RadialGlow {
            center_x_frac,
            center_y_frac,
            radius_x,
            radius_y,
            color,
        } => {
            ctx.paint_list.push(PaintCommand::RadialGlow {
                bounds: content_bounds,
                center: Point::new(
                    content_bounds.x + content_bounds.width * *center_x_frac,
                    content_bounds.y + content_bounds.height * *center_y_frac,
                ),
                radius_x: *radius_x,
                radius_y: *radius_y,
                color: *color,
            });
        }
        ElementKind::Orbit25 {
            time_sec,
            active_workers,
            dark_mode,
            accent,
            scene,
        } => {
            ctx.paint_list.push(PaintCommand::Orbit25 {
                bounds: content_bounds,
                time_sec: *time_sec,
                active_workers: *active_workers,
                dark_mode: *dark_mode,
                accent: *accent,
                scene: scene.clone(),
            });
        }
    }

    let scrolled = scroll.map(|spec| scroll_metrics(tree, spec, layout_node, element, bounds));
    let offset = scrolled.as_ref().map_or(Point::default(), |s| s.0);

    let mut child_ids = Vec::with_capacity(element.children.len());
    if let Some(text) = shown_rich.as_ref() {
        emit_span_actions(text, content_bounds, child_clip, to_screen, ctx, &mut child_ids);
    }
    let (child_origin, child_to_screen) = match element.transform {
        Some(t) => {
            let place = Transform::new(bounds.x, bounds.y, 1.0).then(t);
            ctx.paint_list.push(PaintCommand::PushTransform(place));
            (Point::new(0.0, 0.0), to_screen.then(place))
        }
        None => (Point::new(bounds.x, bounds.y), to_screen),
    };
    for (child_el, child_layout) in element.children.iter().zip(layout_node.children.iter()) {
        if is_layer(child_el) {
            ctx.deferred.push_back(DeferredLayer {
                element: child_el,
                parent_node: node_idx,
                parent_layer: ctx.layer,
            });
            continue;
        }
        let child_id = walk_and_emit(
            tree,
            child_el,
            child_layout,
            child_origin.x - offset.x,
            child_origin.y - offset.y,
            child_clip,
            child_to_screen,
            ctx,
        );
        child_ids.push(child_id);
    }
    if element.transform.is_some() {
        ctx.paint_list.push(PaintCommand::PopTransform);
    }

    let span = NodeSpan {
        first: node_id.0,
        last: ctx.next_id - 1,
    };
    if let (Some(spec), Some((offset, content, natural_height))) = (scroll, scrolled) {
        let mut region = ScrollRegion {
            id: element.test_id.clone().unwrap_or_default(),
            span,
            axis: spec.axis,
            bounds,
            content,
            offset,
            thumb_v: None,
            thumb_h: None,
            pin_key: spec.pin_key.clone(),
            scope_key: spec.scope_key.clone(),
            start_at: spec.start_at.clone(),
            follow: spec.follow.clone(),
            follow_smooth: spec.follow_smooth,
            natural_height,
            measure_height: spec.measure_height,
            on_pull: spec.on_pull.clone(),
            rows: spec.rows.as_ref().map(|window| RowWindow {
                heights: layout_node.children[1..layout_node.children.len() - 1]
                    .iter()
                    .map(|row| tree.layout(row.taffy_id).expect("layout exists").size.height)
                    .collect(),
                ..window.clone()
            }),
        };
        place_thumbs(&mut region);
        for thumb in [region.thumb_v, region.thumb_h].into_iter().flatten() {
            ctx.paint_list.push(PaintCommand::Rect {
                bounds: thumb,
                radii: CornerRadii::all(3.0),
                fill: spec.thumb,
                border: None,
                shadow: None,
            });
        }
        ctx.interaction.scrolls.push(region);
    }
    if let Some(gestures) = gestures {
        ctx.interaction.gestures.push(GestureRegion {
            id: element.test_id.clone().unwrap_or_default(),
            span,
            gestures: gestures.clone(),
        });
    }
    if let Some(horizontal) = interact.and_then(|i| i.group_horizontal) {
        ctx.interaction.groups.push(FocusGroup { span, horizontal });
    }
    if let ElementKind::RichText {
        select: Some(select),
        ..
    } = &element.kind
    {
        ctx.interaction.texts.push(TextNode {
            span,
            key: select.key.clone(),
        });
    }
    let press_guard = interact.and_then(|i| i.press_guard.as_ref());
    if let (Some(key), Some(id)) = (press_guard, &element.test_id) {
        ctx.interaction.press_guards.push(PressGuard {
            id: id.clone(),
            key: key.clone(),
            span,
        });
    }
    if let Some(id) = text_region {
        ctx.interaction.text_regions.push(TextRegion {
            id: id.clone(),
            span,
            commands: (first_command, ctx.paint_list.commands.len()),
        });
    }
    if let ElementKind::Web { id, content, zoom } = &element.kind {
        ctx.web_surfaces.push((
            ctx.paint_list.commands.len(),
            WebSurface {
                id: id.clone(),
                content: content.clone(),
                bounds: to_screen.apply_rect(content_bounds),
                clip: child_clip,
                occluders: Vec::new(),
                corner_radius: element.radii.tl,
                zoom: *zoom,
            },
        ));
    }

    if element.style.overflow_clip {
        ctx.paint_list.push(PaintCommand::PopClip);
    }
    if let Some((motion, now)) = interact.and_then(|i| i.live) {
        let driven = ctx.paint_list.commands[first_command..]
            .iter()
            .enumerate()
            .filter(|(_, command)| motion.drives(command));
        ctx.live
            .extend(driven.map(|(at, _)| (first_command + at, motion, now)));
    }
    if let Some(effects) = effects.filter(|e| e.opacity < 1.0) {
        let opacity = effects.opacity.max(0.0);
        if opacity <= 0.0 {
            ctx.paint_list.commands.truncate(first_command);
            ctx.live.retain(|(at, ..)| *at < first_command);
        } else {
            let mut draws = 0usize;
            let mut all_fadeable = true;
            let mut has_transform = false;
            let mut rects: [Rect; 48] = [Rect::default(); 48];
            for cmd in &ctx.paint_list.commands[first_command..] {
                if matches!(
                    cmd,
                    PaintCommand::PushTransform(_) | PaintCommand::PopTransform
                ) {
                    has_transform = true;
                    continue;
                }
                if matches!(
                    cmd,
                    PaintCommand::PushClip { .. }
                        | PaintCommand::PopClip
                        | PaintCommand::PushOpacity(_)
                        | PaintCommand::PopOpacity
                ) {
                    continue;
                }
                if let Some(b) = fadeable_bounds(cmd) {
                    if draws < rects.len() {
                        rects[draws] = b;
                    }
                } else {
                    all_fadeable = false;
                }
                draws += 1;
            }
            let non_overlapping = all_fadeable
                && !has_transform
                && draws <= rects.len()
                && !rects_overlap(&rects[..draws]);
            if all_fadeable && (draws <= 1 || non_overlapping) {
                for command in &mut ctx.paint_list.commands[first_command..] {
                    command.fade(opacity);
                }
            } else if draws > 0 {
                ctx.paint_list
                    .commands
                    .insert(first_command, PaintCommand::PushOpacity(opacity));
                ctx.paint_list.push(PaintCommand::PopOpacity);
                for (at, ..) in &mut ctx.live {
                    if *at >= first_command {
                        *at += 1;
                    }
                }
            }
        }
    }

    ctx.ui_nodes[node_idx].children = child_ids;
    node_id
}

fn emit_span_actions(
    text: &RichText,
    bounds: Rect,
    clip: Option<Rect>,
    to_screen: Transform,
    ctx: &mut EmitContext<'_>,
    child_ids: &mut Vec<NodeId>,
) {
    if text
        .spans
        .iter()
        .all(|s| s.action.is_none() && s.cmd_action.is_none() && s.hover.is_none())
    {
        return;
    }
    let layout = ctx.measurer.layout_rich(text, Some(bounds.width));
    for (idx, span) in text.spans.iter().enumerate() {
        if span.action.is_none() && span.cmd_action.is_none() && span.hover.is_none() {
            continue;
        }
        let rects: Vec<Rect> = layout
            .boxes
            .iter()
            .filter(|b| b.span as usize == idx)
            .map(|b| {
                to_screen.apply_rect(Rect::new(
                    bounds.x + b.rect.x,
                    bounds.y + b.rect.y,
                    b.rect.width,
                    b.rect.height,
                ))
            })
            .collect();
        let Some(first) = rects.first() else {
            continue;
        };
        let node_id = NodeId(ctx.next_id);
        ctx.next_id += 1;
        let test_id = span.hover.as_ref().map(|hover| {
            let seen = ctx.hovers.entry(hover.clone()).or_default();
            *seen += 1;
            format!("{hover}#{seen}")
        });
        let label = match span.pill.as_ref().filter(|p| !p.suffix.is_empty()) {
            Some(pill) => format!("{}, status: {}", span.text, pill.suffix),
            None => span.text.clone(),
        };
        ctx.ui_nodes.push(SemanticNode {
            id: node_id,
            test_id: test_id.clone(),
            role: Role::Button,
            label,
            value: span.href.clone(),
            bounds: *first,
            focused: false,
            selected: false,
            disabled: false,
            checked: None,
            children: Vec::new(),
        });
        child_ids.push(node_id);
        for rect in rects {
            let visible = clip.map_or(rect, |c| rect.intersect(c));
            if visible.width > 0.0 && visible.height > 0.0 {
                ctx.hit_regions.push(HitRegion {
                    node_id,
                    test_id: test_id.clone(),
                    bounds: visible,
                    action: span.action.clone(),
                    cmd_action: span.cmd_action.clone(),
                    focusable: span.action.is_some(),
                    cursor: if span.action.is_some() {
                        CursorKind::Pointer
                    } else {
                        CursorKind::Default
                    },
                });
            }
        }
    }
}

fn scroll_metrics(
    tree: &taffy::TaffyTree<LeafMeasure<'_>>,
    spec: &ScrollSpec,
    node: &LayoutNode,
    element: &Element,
    bounds: Rect,
) -> (Point, Size, f32) {
    let border = element.border.map_or(0.0, |b| b.width.max(0.0));
    let mut content = Size::default();
    for child in &node.children {
        let l = tree.layout(child.taffy_id).expect("layout exists");
        content.width = content.width.max(l.location.x + l.size.width + l.margin.right);
        content.height = content.height.max(l.location.y + l.size.height + l.margin.bottom);
    }
    let natural_height = if node.children.is_empty() {
        0.0
    } else {
        content.height + element.style.padding.bottom + border
    };
    content.width = if spec.axis.horizontal() {
        (content.width + element.style.padding.right + border).max(bounds.width)
    } else {
        bounds.width
    };
    content.height = if spec.axis.vertical() {
        (content.height + element.style.padding.bottom + border).max(bounds.height)
    } else {
        bounds.height
    };
    let max = Point::new(content.width - bounds.width, content.height - bounds.height);
    let offset = if spec.pinned {
        Point::new(spec.offset.x.clamp(0.0, max.x), max.y)
    } else {
        Point::new(
            spec.offset.x.clamp(0.0, max.x),
            spec.offset.y.clamp(0.0, max.y),
        )
    };
    (offset, content, natural_height)
}

fn place_thumbs(region: &mut ScrollRegion) {
    let (b, c, o, max) = (region.bounds, region.content, region.offset, region.max_offset());
    let along = |view: f32, content: f32, offset: f32, max: f32| {
        let len = (view * view / content).max(THUMB_MIN).min(view);
        (len, (view - len) * offset / max)
    };
    if max.y > 0.5 {
        let (len, at) = along(b.height, c.height, o.y, max.y);
        region.thumb_v = Some(Rect::new(b.right() - THUMB_WIDTH - 2.0, b.y + at, THUMB_WIDTH, len));
    }
    if max.x > 0.5 {
        let (len, at) = along(b.width, c.width, o.x, max.x);
        region.thumb_h = Some(Rect::new(b.x + at, b.bottom() - THUMB_WIDTH - 2.0, len, THUMB_WIDTH));
    }
}

fn fadeable_bounds(command: &PaintCommand) -> Option<Rect> {
    match command {
        PaintCommand::Rect {
            bounds,
            shadow: None,
            ..
        }
        | PaintCommand::Text { bounds, .. }
        | PaintCommand::Icon { bounds, .. }
        | PaintCommand::RadialGlow { bounds, .. } => Some(*bounds),
        PaintCommand::Rect {
            bounds,
            shadow: Some(sh),
            ..
        } => {
            let pad = sh.offset_x.abs().max(sh.offset_y.abs()) + sh.spread.max(0.0) + sh.blur * 2.0;
            Some(Rect::new(
                bounds.x - pad,
                bounds.y - pad,
                bounds.width + pad * 2.0,
                bounds.height + pad * 2.0,
            ))
        }
        _ => None,
    }
}

fn rects_overlap(rects: &[Rect]) -> bool {
    for i in 0..rects.len() {
        let a = rects[i];
        for b in &rects[i + 1..] {
            if a.x < b.x + b.width
                && a.x + a.width > b.x
                && a.y < b.y + b.height
                && a.y + a.height > b.y
            {
                return true;
            }
        }
    }
    false
}

fn emit_layer<'a>(deferred: DeferredLayer<'a>, viewport: Size, ctx: &mut EmitContext<'a>) {
    let element = deferred.element;
    let spec = element
        .interact
        .as_ref()
        .and_then(|i| i.layer.as_ref())
        .expect("only layers are deferred");
    let covers = match spec.kind {
        LayerKind::Modal => true,
        LayerKind::Overlay => spec.anchor.is_none(),
        LayerKind::Popover | LayerKind::Tooltip => false,
    };

    let (tree, node, origin) = if covers {
        let (tree, node) = layout_tree(element, viewport, Some(viewport), None, ctx.measurer);
        (tree, node, Point::default())
    } else {
        let anchor = match &spec.anchor {
            Some(Anchor::Node(id)) => ctx
                .ui_nodes
                .iter()
                .find(|n| n.test_id.as_deref() == Some(id))
                .map(|n| n.bounds),
            Some(Anchor::Point(p)) => Some(Rect::new(p.x, p.y, 0.0, 0.0)),
            None => None,
        };
        let Some(anchor) = anchor else {
            return;
        };
        let (mut tree, mut node) = layout_tree(element, viewport, None, None, ctx.measurer);
        let natural = tree.layout(node.taffy_id).expect("layout exists").size;
        let placed = floating::place(
            anchor,
            Size::new(natural.width, natural.height),
            viewport,
            spec.placement,
        );
        if natural.height > placed.max_height {
            (tree, node) = layout_tree(
                element,
                viewport,
                None,
                Some(placed.max_height),
                ctx.measurer,
            );
        }
        (tree, node, Point::new(placed.x, placed.y))
    };

    let index = ctx.interaction.layers.len();
    ctx.interaction.layers.push(LayerRegion {
        id: element.test_id.clone().unwrap_or_default(),
        parent: deferred.parent_layer,
        span: NodeSpan::default(),
        bounds: Rect::default(),
        kind: spec.kind,
        anchor: spec.anchor.clone(),
        dismiss: spec.dismiss.clone(),
        takes_focus: spec.takes_focus,
        autofocus: spec.autofocus.clone(),
    });
    ctx.layer = Some(index);
    let first = ctx.next_id;
    let (hits, stops, escapes) = (
        ctx.hit_regions.len(),
        ctx.interaction.stops.len(),
        ctx.interaction.escapes.len(),
    );
    if let Some(action) = &spec.dismiss {
        ctx.interaction.escapes.push(EscapeStop {
            node: NodeId(first),
            action: action.clone(),
        });
    }
    let id = walk_and_emit(
        &tree,
        element,
        &node,
        origin.x,
        origin.y,
        None,
        Transform::IDENTITY,
        ctx,
    );
    if spec.inert {
        ctx.hit_regions.truncate(hits);
        ctx.interaction.stops.truncate(stops);
        ctx.interaction.escapes.truncate(escapes);
    }
    ctx.ui_nodes[deferred.parent_node].children.push(id);
    let layer = &mut ctx.interaction.layers[index];
    layer.span = NodeSpan {
        first,
        last: ctx.next_id - 1,
    };
    layer.bounds = ctx.ui_nodes[(first - 1) as usize].bounds;
}
