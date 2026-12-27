use super::groups::{
    bboxes_overlap, extend_group_bbox, flush_deferred_depth0, quads_overlap_any, DeferredDepth0,
    GroupFrame, ScratchPacker, EMPTY_BBOX,
};
use super::UiRenderer;
use crate::atlas::{CachedGlyph, GlyphKey};
use crate::icons;
use crate::orbit25;
use crate::path;
use crate::pipeline::{BatchBind, PassSegment, QuadInstance, SCRATCH_H, SCRATCH_W};
use crate::sprites;
use roger_core::{
    BorderStyle, Color, CornerRadii, GlyphRasterizer, ObjectFit, PaintCommand, PaintList, Point,
    Rect, RichText, Stroke, Transform, VectorPath,
};

impl UiRenderer {
    fn emit_image(
        &mut self,
        clip: [f32; 4],
        bounds: Rect,
        scale: f32,
        source: &str,
        fit: ObjectFit,
        radii: CornerRadii,
    ) {
        let Some(texture) = self.images.texture(source) else {
            return;
        };
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        let (tw, th) = (texture.width as f32, texture.height as f32);
        let (rect, uv_rect) = fit_image(bounds, tw / th, fit);
        let shown = (rect.width * scale / (uv_rect[2] - uv_rect[0]))
            .max(rect.height * scale / (uv_rect[3] - uv_rect[1]) * (tw / th));
        let lod = (tw / shown).log2().max(0.0);
        self.has_content = true;
        self.image_batches.push((
            self.instances.len() as u32,
            BatchBind::Image(texture.bind_group.clone()),
        ));
        self.instances.push(QuadInstance {
            bounds: snap_rect_px(rect, scale),
            clip_rect: clip,
            corner_radii: [radii.tl, radii.tr, radii.br, radii.bl].map(|r| r * scale),
            bg_color: [1.0; 4],
            border_color: [0.0; 4],
            params: [lod, 0.0, 7.0, 0.0],
            uv_rect,
        });
    }

    fn emit_rich_text(
        &mut self,
        queue: &wgpu::Queue,
        clip: [f32; 4],
        bounds: Rect,
        scale: f32,
        text: &RichText,
        rasterizer: &dyn GlyphRasterizer,
    ) {
        let layout = rasterizer.layout_rich_glyphs(text, bounds.width);
        let to_px = |r: Rect| {
            snap_rect_px(
                Rect::new(bounds.x + r.x, bounds.y + r.y, r.width, r.height),
                scale,
            )
        };
        for b in &layout.boxes {
            let span = &text.spans[b.span as usize];
            if let Some(chip) = span.chip {
                let rect = to_px(b.rect);
                let radius = chip.radius * scale;
                let dashed = chip.border.filter(|b| {
                    b.style == BorderStyle::Dashed && b.width > 0.0 && b.color.a > 0.0
                });
                let solid = chip
                    .border
                    .filter(|b| b.style == BorderStyle::Solid && b.width > 0.0 && b.color.a > 0.0)
                    .map(|b| ((b.width * scale).round().max(1.0), b.color));
                if chip.fill.a > 0.0 || solid.is_some() {
                    self.instances.push(box_quad(rect, radius, chip.fill, solid, clip));
                }
                if let Some(b) = dashed {
                    let bw = (b.width * scale).round().max(1.0);
                    emit_dashed_border(&mut self.instances, clip, rect, [radius; 4], bw, b.color);
                }
            }
            if let Some(pill) = &span.pill {
                let pad_x = span.chip.map_or(0.0, |c| c.pad_x);
                if let Some(lead) = pill.lead {
                    match lead {
                        roger_core::PillLead::Icon { kind, color, size } => {
                            let side = (size * scale).round().clamp(4.0, 256.0);
                            if let Some(cached) = self.atlas.get_or_insert_icon(
                                queue,
                                kind,
                                side as u16,
                                icons::rasterize_icon,
                            ) {
                                let ox = (bounds.x + b.rect.x + pad_x) * scale;
                                let oy = (bounds.y + b.rect.y + (b.rect.height - size) * 0.5)
                                    * scale;
                                self.instances.push(glyph_quad(
                                    &cached,
                                    [ox, oy],
                                    clip,
                                    color.to_array(),
                                ));
                            }
                        }
                        roger_core::PillLead::Dot { color, size } => {
                            let dot = Rect::new(
                                b.rect.x + pad_x,
                                b.rect.y + (b.rect.height - size) * 0.5,
                                size,
                                size,
                            );
                            let rect = to_px(dot);
                            self.instances.push(box_quad(
                                rect,
                                size * 0.5 * scale,
                                color,
                                None,
                                clip,
                            ));
                        }
                    }
                }
                if !pill.suffix.is_empty() {
                    let suffix_style = roger_core::TextStyle {
                        font: roger_core::FontKind::Sans.normal(),
                        size: pill.suffix_size,
                        weight: roger_core::FontWeight::Medium,
                        line_height: 1.0,
                        color: pill.suffix_color,
                        align: roger_core::TextAlign::Left,
                        wrap: false,
                    };
                    let suffix_rt = RichText::new(
                        &suffix_style,
                        vec![roger_core::TextSpan::new(pill.suffix.as_str(), &suffix_style)],
                    );
                    let suffix_layout = rasterizer.layout_rich_glyphs(&suffix_rt, f32::INFINITY);
                    let suffix_w = suffix_layout
                        .lines
                        .first()
                        .map_or(suffix_layout.width, |l| l.width);
                    let suffix_base = suffix_layout
                        .glyphs
                        .first()
                        .map_or(pill.suffix_size, |g| g.y);
                    let sx = bounds.x + b.rect.right() - pad_x - suffix_w;
                    let sy = bounds.y + b.baseline - suffix_base;
                    let suffix_px_q4 = px_size_q4(pill.suffix_size, scale);
                    for glyph in &suffix_layout.glyphs {
                        let (int_x, subpixel_x) =
                            quantize_glyph_x((sx + glyph.x) * scale, suffix_px_q4);
                        let key = GlyphKey {
                            ch: glyph.ch,
                            font: roger_core::FontKind::Sans,
                            weight: roger_core::FontWeight::Medium,
                            px_size_q4: suffix_px_q4,
                            subpixel_x,
                            shaped: glyph.shaped,
                        };
                        if let Some(cached) = self.atlas.get_or_insert(queue, key, rasterizer) {
                            let origin = [int_x, ((sy + glyph.y) * scale).round()];
                            self.instances.push(glyph_quad(
                                &cached,
                                origin,
                                clip,
                                pill.suffix_color.to_array(),
                            ));
                        }
                    }
                }
            }
        }

        let clip_top = clip[1] / scale - bounds.y - text.size * 2.0;
        let clip_bottom = (clip[1] + clip[3]) / scale - bounds.y + text.size * 2.0;
        let mut last_span = usize::MAX;
        let mut span_font = roger_core::FontKind::Sans;
        let mut span_weight = roger_core::FontWeight::Regular;
        let mut span_px_q4 = 64u16;
        let mut span_col = [0.0f32; 4];
        for glyph in &layout.glyphs {
            if glyph.y < clip_top || glyph.y > clip_bottom {
                continue;
            }
            if glyph.ch == ' ' && glyph.shaped.is_none() {
                continue;
            }
            let idx = glyph.span as usize;
            if idx != last_span {
                last_span = idx;
                let span = &text.spans[idx];
                span_font = span.font;
                span_weight = span.weight;
                span_px_q4 = px_size_q4(span.size, scale);
                span_col = span.color.to_array();
            }
            let (int_x, subpixel_x) =
                quantize_glyph_x((bounds.x + glyph.x) * scale, span_px_q4);
            let key = GlyphKey {
                ch: glyph.ch,
                font: span_font.base(),
                weight: span_weight,
                px_size_q4: span_px_q4,
                subpixel_x,
                shaped: glyph.shaped,
            };
            if let Some(cached) = self.atlas.get_or_insert(queue, key, rasterizer) {
                let origin = [int_x, ((bounds.y + glyph.y) * scale).round()];
                self.instances
                    .push(glyph_quad(&cached, origin, clip, span_col));
            }
        }

        for b in &layout.boxes {
            let span = &text.spans[b.span as usize];
            let thickness = (span.size / 14.0 * scale).round().max(1.0) / scale;
            let mut rule = |y: f32| {
                let mut rect = to_px(Rect::new(b.rect.x, y, b.rect.width, thickness));
                rect[1] = rect[1].round();
                self.instances
                    .push(box_quad(rect, 0.0, span.color, None, clip));
            };
            if span.underline {
                rule(b.baseline + span.size * 0.14);
            }
            if span.strike {
                rule(b.baseline - span.size * 0.28);
            }
        }
    }

    pub(super) fn build_instances(
        &mut self,
        queue: &wgpu::Queue,
        phys_w: f32,
        phys_h: f32,
        scale: f32,
        paint_list: &PaintList,
        rasterizer: &dyn GlyphRasterizer,
    ) {
        self.instances.clear();
        self.scratch_instances.clear();
        self.image_batches.clear();
        self.pass_segments.clear();
        self.has_content = false;
        self.max_group_depth = 0;
        self.transform_stack.clear();
        self.clip_stack.clear();
        self.clip_stack.push([0.0, 0.0, phys_w, phys_h]);

        let mut group_stack: Vec<GroupFrame> = Vec::new();
        let mut deferred = DeferredDepth0::default();
        let mut scratch_packer = ScratchPacker::default();
        let mut main_cleared = false;
        let mut seg_start = 0u32;

        let root_scale = scale;
        for cmd in &paint_list.commands {
            let transform = self.transform_stack.last().copied().unwrap_or_default();
            let scale = root_scale * transform.scale;
            let moved;
            let cmd = if transform.x == 0.0 && transform.y == 0.0 {
                cmd
            } else {
                moved = translated(cmd, transform.x / transform.scale, transform.y / transform.scale);
                &moved
            };
            let current_clip = *self.clip_stack.last().unwrap_or(&[0.0, 0.0, phys_w, phys_h]);
            let track_main_overlap = group_stack.is_empty()
                && !deferred.bboxes.is_empty()
                && !matches!(
                    cmd,
                    PaintCommand::PushClip { .. }
                        | PaintCommand::PopClip
                        | PaintCommand::PushTransform(_)
                        | PaintCommand::PopTransform
                        | PaintCommand::PushOpacity(_)
                        | PaintCommand::PopOpacity
                );
            let before_inst = self.instances.len();
            let before_batch = self.image_batches.len();
            match cmd {
                PaintCommand::PushClip { bounds } => {
                    let bx0 = (bounds.x * scale).round();
                    let by0 = (bounds.y * scale).round();
                    let bx1 = ((bounds.x + bounds.width) * scale).round();
                    let by1 = ((bounds.y + bounds.height) * scale).round();
                    let x0 = current_clip[0].max(bx0);
                    let y0 = current_clip[1].max(by0);
                    let x1 = (current_clip[0] + current_clip[2]).min(bx1);
                    let y1 = (current_clip[1] + current_clip[3]).min(by1);
                    self.clip_stack
                        .push([x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]);
                }
                PaintCommand::PopClip => {
                    if self.clip_stack.len() > 1 {
                        self.clip_stack.pop();
                    }
                }
                PaintCommand::Rect {
                    bounds,
                    radii,
                    fill,
                    border,
                    shadow,
                } => {
                    let pad = shadow.map_or(2.0, |sh| {
                        (sh.offset_x.abs().max(sh.offset_y.abs()) + sh.spread.max(0.0) + sh.blur * 2.0)
                            .max(2.0)
                    });
                    if !intersects_clip(*bounds, pad, scale, current_clip) {
                        continue;
                    }
                    if let Some(sh) = shadow {
                        if sh.color.a > 0.0 {
                            let sx = (bounds.x + sh.offset_x - sh.spread) * scale;
                            let sy = (bounds.y + sh.offset_y - sh.spread) * scale;
                            let sw = (bounds.width + sh.spread * 2.0).max(0.0) * scale;
                            let sh_h = (bounds.height + sh.spread * 2.0).max(0.0) * scale;
                            let sr = [
                                (radii.tl + sh.spread).max(0.0) * scale,
                                (radii.tr + sh.spread).max(0.0) * scale,
                                (radii.br + sh.spread).max(0.0) * scale,
                                (radii.bl + sh.spread).max(0.0) * scale,
                            ];
                            self.instances.push(QuadInstance {
                                bounds: [sx, sy, sw, sh_h],
                                clip_rect: current_clip,
                                corner_radii: sr,
                                bg_color: sh.color.to_array(),
                                border_color: [0.0; 4],
                                params: [0.0, (sh.blur * scale).max(0.0), 1.0, 0.0],
                                uv_rect: [0.0; 4],
                            });
                        }
                    }

                    let dashed_border = border.filter(|b| {
                        b.style == BorderStyle::Dashed && b.width > 0.0 && b.color.a > 0.0
                    });
                    let (border_w, border_col) = match border {
                        Some(b)
                            if b.style == BorderStyle::Solid && b.width > 0.0 && b.color.a > 0.0 =>
                        {
                            ((b.width * scale).round().max(1.0), b.color.to_array())
                        }
                        _ => (0.0, [0.0; 4]),
                    };
                    let rect_px = snap_rect_px(*bounds, scale);
                    let radii_px = [
                        radii.tl * scale,
                        radii.tr * scale,
                        radii.br * scale,
                        radii.bl * scale,
                    ];

                    if fill.a > 0.0 || border_w > 0.0 {
                        let sharp_solid = border_w == 0.0
                            && radii.tl == 0.0
                            && radii.tr == 0.0
                            && radii.br == 0.0
                            && radii.bl == 0.0;
                        self.instances.push(QuadInstance {
                            bounds: rect_px,
                            clip_rect: current_clip,
                            corner_radii: radii_px,
                            bg_color: fill.to_array(),
                            border_color: border_col,
                            params: [border_w, 0.0, if sharp_solid { 4.0 } else { 0.0 }, 0.0],
                            uv_rect: [0.0; 4],
                        });
                    }
                    if let Some(b) = dashed_border {
                        let bw = (b.width * scale).round().max(1.0);
                        self.has_content = true;
                        emit_dashed_border(
                            &mut self.instances,
                            current_clip,
                            rect_px,
                            radii_px,
                            bw,
                            b.color,
                        );
                    }
                }
                PaintCommand::RadialGlow {
                    bounds,
                    center,
                    radius_x,
                    radius_y,
                    color,
                } => {
                    if *radius_x <= 0.0 || *radius_y <= 0.0 || color.a <= 0.0 {
                        continue;
                    }
                    let bx0 = bounds.x * scale;
                    let by0 = bounds.y * scale;
                    let bx1 = (bounds.x + bounds.width) * scale;
                    let by1 = (bounds.y + bounds.height) * scale;
                    let cx0 = current_clip[0].max(bx0);
                    let cy0 = current_clip[1].max(by0);
                    let cx1 = (current_clip[0] + current_clip[2]).min(bx1);
                    let cy1 = (current_clip[1] + current_clip[3]).min(by1);
                    let clip = [cx0, cy0, (cx1 - cx0).max(0.0), (cy1 - cy0).max(0.0)];
                    if clip[2] <= 0.0 || clip[3] <= 0.0 {
                        continue;
                    }
                    let rx = *radius_x * scale;
                    let ry = *radius_y * scale;
                    let gx = center.x * scale - rx;
                    let gy = center.y * scale - ry;
                    self.instances.push(QuadInstance {
                        bounds: [gx, gy, rx * 2.0, ry * 2.0],
                        clip_rect: clip,
                        corner_radii: [0.0; 4],
                        bg_color: color.to_array(),
                        border_color: [0.0; 4],
                        params: [0.0, 0.0, 3.0, 0.0],
                        uv_rect: [0.0; 4],
                    });
                }
                PaintCommand::Text {
                    bounds,
                    text,
                    style,
                } => {
                    if text.is_empty()
                        || style.color.a <= 0.0
                        || !intersects_clip(*bounds, 6.0, scale, current_clip)
                    {
                        continue;
                    }
                    let glyphs = rasterizer.layout_text(text, style, *bounds, scale);
                    let col = style.color.to_array();
                    let px_q4 = px_size_q4(style.size, scale);
                    for glyph in glyphs {
                        let (int_x, subpixel_x) = quantize_glyph_x(glyph.x * scale, px_q4);
                        let key = GlyphKey {
                            ch: glyph.ch,
                            font: glyph.font.base(),
                            weight: glyph.weight,
                            px_size_q4: px_q4,
                            subpixel_x,
                            shaped: glyph.shaped,
                        };
                        if let Some(cached) = self.atlas.get_or_insert(queue, key, rasterizer) {
                            let origin = [int_x, (glyph.y * scale).round()];
                            self.instances
                                .push(glyph_quad(&cached, origin, current_clip, col));
                        }
                    }
                }
                PaintCommand::RichText { bounds, text, .. } => {
                    if !intersects_clip(*bounds, 10.0, scale, current_clip) {
                        continue;
                    }
                    self.emit_rich_text(queue, current_clip, *bounds, scale, text, rasterizer);
                }
                PaintCommand::Image {
                    bounds,
                    source,
                    fit,
                    radii,
                } => {
                    if !intersects_clip(*bounds, 1.0, scale, current_clip) {
                        continue;
                    }
                    self.emit_image(current_clip, *bounds, scale, source, *fit, *radii);
                }
                PaintCommand::Path { path, fill, stroke } => {
                    if current_clip[2] <= 0.0 || current_clip[3] <= 0.0 {
                        continue;
                    }
                    let before = self.instances.len();
                    let to_px = Transform::new(0.0, 0.0, root_scale).then(transform);
                    path::emit_path(
                        &mut self.instances,
                        current_clip,
                        to_px,
                        path,
                        *fill,
                        *stroke,
                    );
                    if self.instances.len() > before {
                        self.has_content = true;
                    }
                }
                PaintCommand::PushTransform(inner) => {
                    self.transform_stack.push(transform.then(*inner));
                }
                PaintCommand::PopTransform => {
                    self.transform_stack.pop();
                }
                PaintCommand::PushOpacity(opacity) => {
                    if group_stack.is_empty() {
                        group_stack.push(GroupFrame {
                            depth: 0,
                            opacity: opacity.clamp(0.0, 1.0),
                            cleared: false,
                            bbox: EMPTY_BBOX,
                            deferred_start: Some((self.instances.len(), self.image_batches.len())),
                        });
                    } else {
                        if let Some((g_start, b_start)) = group_stack[0].deferred_start.take() {
                            let outer_quads = self.instances.split_off(g_start);
                            let mut outer_batches = self.image_batches.split_off(b_start);
                            flush_deferred_depth0(
                                &mut deferred,
                                &mut self.instances,
                                &mut self.image_batches,
                                &mut self.pass_segments,
                                &mut main_cleared,
                                &mut seg_start,
                            );
                            let main_end = self.instances.len() as u32;
                            if main_end > seg_start {
                                self.pass_segments.push(PassSegment {
                                    target: None,
                                    clear: !main_cleared,
                                    start: seg_start,
                                    end: main_end,
                                });
                                main_cleared = true;
                                seg_start = main_end;
                            }
                            let base = self.instances.len() as u32;
                            for (idx, _) in &mut outer_batches {
                                *idx = base + (*idx - g_start as u32);
                            }
                            self.instances.extend(outer_quads);
                            self.image_batches.extend(outer_batches);
                            self.max_group_depth = self.max_group_depth.max(1);
                        }
                        let end = self.instances.len() as u32;
                        if end > seg_start {
                            if let Some(frame) = group_stack.last_mut() {
                                extend_group_bbox(
                                    &mut frame.bbox,
                                    &self.instances[seg_start as usize..end as usize],
                                );
                                self.pass_segments.push(PassSegment {
                                    target: Some(frame.depth),
                                    clear: !frame.cleared,
                                    start: seg_start,
                                    end,
                                });
                                frame.cleared = true;
                            }
                        }
                        let depth = group_stack.len();
                        self.max_group_depth = self.max_group_depth.max(depth + 1);
                        group_stack.push(GroupFrame {
                            depth,
                            opacity: opacity.clamp(0.0, 1.0),
                            cleared: false,
                            bbox: EMPTY_BBOX,
                            deferred_start: None,
                        });
                        seg_start = end;
                    }
                }
                PaintCommand::PopOpacity => {
                    if let Some(mut frame) = group_stack.pop() {
                        if let Some((g_start, b_start)) = frame.deferred_start {
                            let group_quads = self.instances.split_off(g_start);
                            let group_batches = self.image_batches.split_off(b_start);
                            if !group_quads.is_empty() && frame.opacity > 0.0 {
                                let mut bbox = EMPTY_BBOX;
                                extend_group_bbox(&mut bbox, &group_quads);
                                if bbox[0] < bbox[2] && bbox[1] < bbox[3] {
                                    let bx0 = (bbox[0] - 2.0).floor().clamp(0.0, phys_w);
                                    let by0 = (bbox[1] - 2.0).floor().clamp(0.0, phys_h);
                                    let bx1 = (bbox[2] + 2.0).ceil().clamp(0.0, phys_w);
                                    let by1 = (bbox[3] + 2.0).ceil().clamp(0.0, phys_h);
                                    if bx1 > bx0 && by1 > by0 {
                                        let gw = (bx1 - bx0) as u32;
                                        let gh = (by1 - by0) as u32;
                                        let tight = [bx0, by0, bx1, by1];
                                        let scratch_slot = if group_batches.is_empty()
                                            && group_quads.iter().all(|q| q.params[2] <= 6.5)
                                        {
                                            scratch_packer.alloc(gw, gh)
                                        } else {
                                            None
                                        };
                                        if let Some((sx, sy)) = scratch_slot {
                                            if !deferred.bboxes.is_empty()
                                                && deferred
                                                    .bboxes
                                                    .iter()
                                                    .any(|b| bboxes_overlap(*b, tight))
                                            {
                                                flush_deferred_depth0(
                                                    &mut deferred,
                                                    &mut self.instances,
                                                    &mut self.image_batches,
                                                    &mut self.pass_segments,
                                                    &mut main_cleared,
                                                    &mut seg_start,
                                                );
                                            }
                                            let dx = sx as f32 - bx0;
                                            let dy = sy as f32 - by0;
                                            let sx0 = sx as f32;
                                            let sy0 = sy as f32;
                                            let sx1 = sx0 + gw as f32;
                                            let sy1 = sy0 + gh as f32;
                                            for mut q in group_quads {
                                                q.bounds[0] += dx;
                                                q.bounds[1] += dy;
                                                let cx0 = (q.clip_rect[0] + dx).max(sx0);
                                                let cy0 = (q.clip_rect[1] + dy).max(sy0);
                                                let cx1 =
                                                    (q.clip_rect[0] + q.clip_rect[2] + dx).min(sx1);
                                                let cy1 =
                                                    (q.clip_rect[1] + q.clip_rect[3] + dy).min(sy1);
                                                q.clip_rect = [
                                                    cx0,
                                                    cy0,
                                                    (cx1 - cx0).max(0.0),
                                                    (cy1 - cy0).max(0.0),
                                                ];
                                                self.scratch_instances.push(q);
                                            }
                                            let blit_idx = self.instances.len() as u32;
                                            self.has_content = true;
                                            self.image_batches
                                                .push((blit_idx, BatchBind::Scratch));
                                            self.instances.push(QuadInstance {
                                                bounds: [bx0, by0, gw as f32, gh as f32],
                                                clip_rect: current_clip,
                                                corner_radii: [0.0; 4],
                                                bg_color: [1.0, 1.0, 1.0, frame.opacity],
                                                border_color: [0.0; 4],
                                                params: [0.0, 1.0, 7.0, 0.0],
                                                uv_rect: [
                                                    sx0 / SCRATCH_W as f32,
                                                    sy0 / SCRATCH_H as f32,
                                                    sx1 / SCRATCH_W as f32,
                                                    sy1 / SCRATCH_H as f32,
                                                ],
                                            });
                                            self.image_batches.push((
                                                self.instances.len() as u32,
                                                BatchBind::Blank,
                                            ));
                                        } else {
                                            if deferred
                                                .bboxes
                                                .iter()
                                                .any(|b| bboxes_overlap(*b, tight))
                                            {
                                                flush_deferred_depth0(
                                                    &mut deferred,
                                                    &mut self.instances,
                                                    &mut self.image_batches,
                                                    &mut self.pass_segments,
                                                    &mut main_cleared,
                                                    &mut seg_start,
                                                );
                                            }
                                            let rel_base = deferred.quads.len() as u32;
                                            deferred.quads.extend(group_quads);
                                            for (idx, bind) in group_batches {
                                                deferred.batches.push((
                                                    rel_base + (idx - g_start as u32),
                                                    bind,
                                                ));
                                            }
                                            deferred.blits.push(QuadInstance {
                                                bounds: [bx0, by0, bx1 - bx0, by1 - by0],
                                                clip_rect: current_clip,
                                                corner_radii: [0.0; 4],
                                                bg_color: [1.0, 1.0, 1.0, frame.opacity],
                                                border_color: [0.0; 4],
                                                params: [0.0, 1.0, 7.0, 0.0],
                                                uv_rect: [
                                                    bx0 / phys_w,
                                                    by0 / phys_h,
                                                    bx1 / phys_w,
                                                    by1 / phys_h,
                                                ],
                                            });
                                            deferred.bboxes.push(tight);
                                            self.has_content = true;
                                            self.max_group_depth = self.max_group_depth.max(1);
                                        }
                                    }
                                }
                            }
                        } else {
                            let end = self.instances.len() as u32;
                            let drew = frame.cleared || end > seg_start;
                            if end > seg_start {
                                extend_group_bbox(
                                    &mut frame.bbox,
                                    &self.instances[seg_start as usize..end as usize],
                                );
                                self.pass_segments.push(PassSegment {
                                    target: Some(frame.depth),
                                    clear: !frame.cleared,
                                    start: seg_start,
                                    end,
                                });
                            }
                            seg_start = end;
                            if drew
                                && frame.opacity > 0.0
                                && frame.bbox[0] < frame.bbox[2]
                                && frame.bbox[1] < frame.bbox[3]
                            {
                                let bx0 = (frame.bbox[0] - 2.0).floor().clamp(0.0, phys_w);
                                let by0 = (frame.bbox[1] - 2.0).floor().clamp(0.0, phys_h);
                                let bx1 = (frame.bbox[2] + 2.0).ceil().clamp(0.0, phys_w);
                                let by1 = (frame.bbox[3] + 2.0).ceil().clamp(0.0, phys_h);
                                if bx1 > bx0 && by1 > by0 {
                                    let blit_idx = self.instances.len() as u32;
                                    self.has_content = true;
                                    self.image_batches
                                        .push((blit_idx, BatchBind::Group(frame.depth)));
                                    self.instances.push(QuadInstance {
                                        bounds: [bx0, by0, bx1 - bx0, by1 - by0],
                                        clip_rect: current_clip,
                                        corner_radii: [0.0; 4],
                                        bg_color: [1.0, 1.0, 1.0, frame.opacity],
                                        border_color: [0.0; 4],
                                        params: [0.0, 1.0, 7.0, 0.0],
                                        uv_rect: [
                                            bx0 / phys_w,
                                            by0 / phys_h,
                                            bx1 / phys_w,
                                            by1 / phys_h,
                                        ],
                                    });
                                    self.image_batches
                                        .push((self.instances.len() as u32, BatchBind::Blank));
                                }
                            }
                        }
                    }
                }
                PaintCommand::Icon {
                    bounds,
                    icon,
                    color,
                    rotation,
                } => {
                    if bounds.width <= 0.0
                        || bounds.height <= 0.0
                        || color.a <= 0.0
                        || !intersects_clip(*bounds, 2.0, scale, current_clip)
                    {
                        continue;
                    }
                    let bw = bounds.width * scale;
                    let bh = bounds.height * scale;
                    let side = bw.min(bh).round().clamp(4.0, 256.0);
                    let px_size = side as u16;
                    if let Some(cached) =
                        self.atlas
                            .get_or_insert_icon(queue, *icon, px_size, icons::rasterize_icon)
                    {
                        let ox = bounds.x * scale + (bw - side) * 0.5;
                        let oy = bounds.y * scale + (bh - side) * 0.5;
                        let mut quad = glyph_quad(
                            &cached,
                            [ox, oy],
                            current_clip,
                            color.to_array(),
                        );
                        quad.params[3] = *rotation;
                        self.instances.push(quad);
                    }
                }
                PaintCommand::PixelArt { bounds, sprite } => {
                    if !intersects_clip(*bounds, 2.0, scale, current_clip) {
                        continue;
                    }
                    let logical_s = bounds.width.min(bounds.height);
                    if *sprite == roger_core::PixelSpriteKind::RogerAppIcon
                        && logical_s > 0.0
                        && logical_s <= 48.0
                    {
                        let bw = bounds.width * scale;
                        let bh = bounds.height * scale;
                        let side = bw.min(bh).round().clamp(4.0, 256.0);
                        let px_size = side as u16;
                        if let Some(cached) = self.atlas.get_or_insert_sprite(
                            queue,
                            px_size,
                            sprites::rasterize_roger_app_icon,
                        ) {
                            let ox = bounds.x * scale + (bw - side) * 0.5;
                            let oy = bounds.y * scale + (bh - side) * 0.5;
                            self.instances.push(glyph_quad(
                                &cached,
                                [ox, oy],
                                current_clip,
                                [1.0, 1.0, 1.0, 1.0],
                            ));
                            continue;
                        }
                    }
                    sprites::emit_pixel_art(
                        &mut self.instances,
                        current_clip,
                        *bounds,
                        scale,
                        *sprite,
                    );
                }
                PaintCommand::Orbit25 {
                    bounds,
                    time_sec,
                    active_workers,
                    dark_mode,
                    accent,
                    scene,
                } => {
                    orbit25::emit_orbit25_cached(
                        &mut self.instances,
                        &mut self.orbit_cache,
                        current_clip,
                        *bounds,
                        (phys_w, phys_h),
                        scale,
                        *time_sec,
                        *active_workers,
                        *dark_mode,
                        *accent,
                        scene,
                    );
                }
            }
            if track_main_overlap
                && self.instances.len() > before_inst
                && quads_overlap_any(&self.instances[before_inst..], &deferred.bboxes)
            {
                let saved_quads = self.instances.split_off(before_inst);
                let mut saved_batches = self.image_batches.split_off(before_batch);
                flush_deferred_depth0(
                    &mut deferred,
                    &mut self.instances,
                    &mut self.image_batches,
                    &mut self.pass_segments,
                    &mut main_cleared,
                    &mut seg_start,
                );
                let base = self.instances.len() as u32;
                for (idx, _) in &mut saved_batches {
                    *idx = base + (*idx - before_inst as u32);
                }
                self.instances.extend(saved_quads);
                self.image_batches.extend(saved_batches);
            }
        }
        flush_deferred_depth0(
            &mut deferred,
            &mut self.instances,
            &mut self.image_batches,
            &mut self.pass_segments,
            &mut main_cleared,
            &mut seg_start,
        );
        let end = self.instances.len() as u32;
        if end > seg_start || !main_cleared {
            self.pass_segments.push(PassSegment {
                target: None,
                clear: !main_cleared,
                start: seg_start,
                end,
            });
        }
    }
}

fn fit_image(bounds: Rect, aspect: f32, fit: ObjectFit) -> (Rect, [f32; 4]) {
    let box_aspect = bounds.width / bounds.height;
    match fit {
        ObjectFit::Fill => (bounds, [0.0, 0.0, 1.0, 1.0]),
        ObjectFit::Contain => {
            let (w, h) = if aspect > box_aspect {
                (bounds.width, bounds.width / aspect)
            } else {
                (bounds.height * aspect, bounds.height)
            };
            let rect = Rect::new(
                bounds.x + (bounds.width - w) * 0.5,
                bounds.y + (bounds.height - h) * 0.5,
                w,
                h,
            );
            (rect, [0.0, 0.0, 1.0, 1.0])
        }
        ObjectFit::Cover => {
            let (u, v) = if aspect > box_aspect {
                (box_aspect / aspect, 1.0)
            } else {
                (1.0, aspect / box_aspect)
            };
            let (x, y) = ((1.0 - u) * 0.5, (1.0 - v) * 0.5);
            (bounds, [x, y, x + u, y + v])
        }
    }
}

fn emit_dashed_border(
    instances: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    rect_px: [f32; 4],
    radii_px: [f32; 4],
    border_w: f32,
    color: Color,
) {
    let half = border_w * 0.5;
    let x0 = rect_px[0] + half;
    let y0 = rect_px[1] + half;
    let x1 = rect_px[0] + rect_px[2] - half;
    let y1 = rect_px[1] + rect_px[3] - half;
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let max_r = ((x1 - x0).min(y1 - y0) * 0.5).max(0.0);
    let r = [
        (radii_px[0] - half).clamp(0.0, max_r),
        (radii_px[1] - half).clamp(0.0, max_r),
        (radii_px[2] - half).clamp(0.0, max_r),
        (radii_px[3] - half).clamp(0.0, max_r),
    ];
    const K: f32 = 0.552_284_8;
    let mut p = VectorPath::default().move_to(Point::new(x0 + r[0], y0));
    p = p.line_to(Point::new(x1 - r[1], y0));
    if r[1] > 0.0 {
        let k = r[1] * K;
        p = p.cubic_to(
            Point::new(x1 - r[1] + k, y0),
            Point::new(x1, y0 + r[1] - k),
            Point::new(x1, y0 + r[1]),
        );
    }
    p = p.line_to(Point::new(x1, y1 - r[2]));
    if r[2] > 0.0 {
        let k = r[2] * K;
        p = p.cubic_to(
            Point::new(x1, y1 - r[2] + k),
            Point::new(x1 - r[2] + k, y1),
            Point::new(x1 - r[2], y1),
        );
    }
    p = p.line_to(Point::new(x0 + r[3], y1));
    if r[3] > 0.0 {
        let k = r[3] * K;
        p = p.cubic_to(
            Point::new(x0 + r[3] - k, y1),
            Point::new(x0, y1 - r[3] + k),
            Point::new(x0, y1 - r[3]),
        );
    }
    p = p.line_to(Point::new(x0, y0 + r[0]));
    if r[0] > 0.0 {
        let k = r[0] * K;
        p = p.cubic_to(
            Point::new(x0, y0 + r[0] - k),
            Point::new(x0 + r[0] - k, y0),
            Point::new(x0 + r[0], y0),
        );
    }
    p = p.close();
    let dash = (border_w * 3.0).max(2.0);
    path::emit_path(
        instances,
        clip,
        Transform::IDENTITY,
        &p,
        None,
        Some(Stroke {
            width: border_w,
            color,
            dash: Some((dash, dash)),
        }),
    );
}

fn intersects_clip(bounds: Rect, pad: f32, scale: f32, clip: [f32; 4]) -> bool {
    if clip[2] <= 0.0 || clip[3] <= 0.0 {
        return false;
    }
    let x0 = (bounds.x - pad) * scale;
    let y0 = (bounds.y - pad) * scale;
    let x1 = (bounds.x + bounds.width + pad) * scale;
    let y1 = (bounds.y + bounds.height + pad) * scale;
    x1 > clip[0] && x0 < clip[0] + clip[2] && y1 > clip[1] && y0 < clip[1] + clip[3]
}

fn snap_rect_px(bounds: Rect, scale: f32) -> [f32; 4] {
    let x0 = (bounds.x * scale).round();
    let y0 = (bounds.y * scale).round();
    let x1 = ((bounds.x + bounds.width) * scale).round();
    let y1 = ((bounds.y + bounds.height) * scale).round();
    let w = if bounds.width > 0.0 {
        (x1 - x0).max(1.0)
    } else {
        0.0
    };
    let h = if bounds.height > 0.0 {
        (y1 - y0).max(1.0)
    } else {
        0.0
    };
    [x0, y0, w, h]
}

fn translated(cmd: &PaintCommand, dx: f32, dy: f32) -> PaintCommand {
    let mut out = cmd.clone();
    match &mut out {
        PaintCommand::Rect { bounds, .. }
        | PaintCommand::Text { bounds, .. }
        | PaintCommand::Icon { bounds, .. }
        | PaintCommand::PixelArt { bounds, .. }
        | PaintCommand::Orbit25 { bounds, .. }
        | PaintCommand::PushClip { bounds }
        | PaintCommand::RichText { bounds, .. }
        | PaintCommand::Image { bounds, .. } => {
            bounds.x += dx;
            bounds.y += dy;
        }
        PaintCommand::RadialGlow { bounds, center, .. } => {
            bounds.x += dx;
            bounds.y += dy;
            *center = Point::new(center.x + dx, center.y + dy);
        }
        PaintCommand::PopClip
        | PaintCommand::Path { .. }
        | PaintCommand::PushTransform(_)
        | PaintCommand::PopTransform
        | PaintCommand::PushOpacity(_)
        | PaintCommand::PopOpacity => {}
    }
    out
}

fn px_size_q4(logical_size: f32, scale: f32) -> u16 {
    (logical_size * scale * 4.0).round().clamp(32.0, 1024.0) as u16
}

fn quantize_glyph_x(phys_x: f32, px_q4: u16) -> (f32, u8) {
    if px_q4 > 256 {
        return (phys_x.round(), 0);
    }
    let q = (phys_x * 4.0).round() as i32;
    (q.div_euclid(4) as f32, q.rem_euclid(4) as u8)
}

fn glyph_quad(
    cached: &CachedGlyph,
    origin: [f32; 2],
    clip_rect: [f32; 4],
    bg_color: [f32; 4],
) -> QuadInstance {
    let kind = if cached.is_color { 6.0 } else { 2.0 };
    QuadInstance {
        bounds: [
            origin[0].round() + cached.offset_x.round(),
            origin[1].round() + cached.offset_y.round(),
            cached.width as f32,
            cached.height as f32,
        ],
        clip_rect,
        corner_radii: [0.0; 4],
        bg_color,
        border_color: [0.0; 4],
        params: [0.0, 0.0, kind, 0.0],
        uv_rect: cached.uv_rect,
    }
}

fn box_quad(
    rect: [f32; 4],
    radius: f32,
    fill: Color,
    border: Option<(f32, Color)>,
    clip_rect: [f32; 4],
) -> QuadInstance {
    let (border_w, border_color) = border.map_or((0.0, [0.0; 4]), |(w, c)| (w, c.to_array()));
    QuadInstance {
        bounds: rect,
        clip_rect,
        corner_radii: [radius; 4],
        bg_color: fill.to_array(),
        border_color,
        params: [
            border_w,
            0.0,
            if radius == 0.0 && border_w == 0.0 { 4.0 } else { 0.0 },
            0.0,
        ],
        uv_rect: [0.0; 4],
    }
}
