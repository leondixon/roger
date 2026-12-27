use crate::QuadInstance;
use roger_core::{Color, IconKind, Rect};
use std::f32::consts::{FRAC_PI_4, PI, TAU};

pub fn emit_icon(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    bounds: Rect,
    scale: f32,
    icon: IconKind,
    color: Color,
) {
    let bx = bounds.x * scale;
    let by = bounds.y * scale;
    let bw = bounds.width * scale;
    let bh = bounds.height * scale;
    if bw <= 0.0 || bh <= 0.0 || color.a <= 0.0 {
        return;
    }
    let s = bw.min(bh);
    let ox = bx + (bw - s) * 0.5;
    let oy = by + (bh - s) * 0.5;
    let stroke = (s * 0.092).max(1.25 * scale);
    let col = color.to_array();

    let pt = |u: f32, v: f32| -> (f32, f32) { (ox + u * s, oy + v * s) };

    match icon {
        IconKind::Dot => {
            push_circle(out, clip_rect, ox + s * 0.5, oy + s * 0.5, s * 0.28, col);
        }
        IconKind::CircleDot => {
            let pad = s * 0.12;
            let d = s - pad * 2.0;
            push_outline_rect(
                out,
                clip_rect,
                [ox + pad, oy + pad, d, d],
                [d * 0.5; 4],
                stroke,
                col,
            );
            push_circle(out, clip_rect, ox + s * 0.5, oy + s * 0.5, s * 0.13, col);
        }
        IconKind::Stop => {
            let pad = s * 0.22;
            let side = s - pad * 2.0;
            push_rect(
                out,
                clip_rect,
                [ox + pad, oy + pad, side, side],
                [s * 0.12; 4],
                col,
            );
        }
        IconKind::Plus => {
            let (a0, b0) = pt(0.20, 0.50);
            let (a1, b1) = pt(0.80, 0.50);
            let (c0, d0) = pt(0.50, 0.20);
            let (c1, d1) = pt(0.50, 0.80);
            push_segment(out, clip_rect, a0, b0, a1, b1, stroke, col);
            push_segment(out, clip_rect, c0, d0, c1, d1, stroke, col);
        }
        IconKind::X => {
            let (x0, y0) = pt(0.24, 0.24);
            let (x1, y1) = pt(0.76, 0.76);
            let (x2, y2) = pt(0.76, 0.24);
            let (x3, y3) = pt(0.24, 0.76);
            push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);
            push_segment(out, clip_rect, x2, y2, x3, y3, stroke, col);
        }
        IconKind::Check => {
            let (x0, y0) = pt(0.18, 0.52);
            let (x1, y1) = pt(0.40, 0.74);
            let (x2, y2) = pt(0.82, 0.28);
            push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);
            push_segment(out, clip_rect, x1, y1, x2, y2, stroke, col);
        }
        IconKind::ChevronLeft => {
            let (x0, y0) = pt(0.62, 0.22);
            let (x1, y1) = pt(0.36, 0.50);
            let (x2, y2) = pt(0.62, 0.78);
            push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);
            push_segment(out, clip_rect, x1, y1, x2, y2, stroke, col);
        }
        IconKind::ChevronRight => {
            let (x0, y0) = pt(0.38, 0.22);
            let (x1, y1) = pt(0.64, 0.50);
            let (x2, y2) = pt(0.38, 0.78);
            push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);
            push_segment(out, clip_rect, x1, y1, x2, y2, stroke, col);
        }
        IconKind::ChevronUp => {
            let (x0, y0) = pt(0.22, 0.62);
            let (x1, y1) = pt(0.50, 0.36);
            let (x2, y2) = pt(0.78, 0.62);
            push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);
            push_segment(out, clip_rect, x1, y1, x2, y2, stroke, col);
        }
        IconKind::ChevronDown => {
            let (x0, y0) = pt(0.22, 0.38);
            let (x1, y1) = pt(0.50, 0.64);
            let (x2, y2) = pt(0.78, 0.38);
            push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);
            push_segment(out, clip_rect, x1, y1, x2, y2, stroke, col);
        }
        IconKind::ArrowUp => {
            let (s0, t0) = pt(0.50, 0.80);
            let (s1, t1) = pt(0.50, 0.22);
            let (l0, l1) = pt(0.25, 0.46);
            let (r0, r1) = pt(0.75, 0.46);
            push_segment(out, clip_rect, s0, t0, s1, t1, stroke, col);
            push_segment(out, clip_rect, l0, l1, s1, t1, stroke, col);
            push_segment(out, clip_rect, r0, r1, s1, t1, stroke, col);
        }
        IconKind::Send => {
            let (tip_x, tip_y) = pt(0.86, 0.14);
            let (left_x, left_y) = pt(0.14, 0.44);
            let (mid_x, mid_y) = pt(0.45, 0.55);
            let (bot_x, bot_y) = pt(0.56, 0.86);
            push_segment(out, clip_rect, left_x, left_y, tip_x, tip_y, stroke, col);
            push_segment(out, clip_rect, tip_x, tip_y, bot_x, bot_y, stroke, col);
            push_segment(out, clip_rect, bot_x, bot_y, mid_x, mid_y, stroke, col);
            push_segment(out, clip_rect, mid_x, mid_y, left_x, left_y, stroke, col);
            push_segment(out, clip_rect, mid_x, mid_y, tip_x, tip_y, stroke * 0.9, col);
        }
        IconKind::Sparkle => {
            let (top_x, top_y) = pt(0.48, 0.12);
            let (bot_x, bot_y) = pt(0.48, 0.88);
            let (left_x, left_y) = pt(0.10, 0.50);
            let (right_x, right_y) = pt(0.86, 0.50);
            let (q1x, q1y) = pt(0.58, 0.40);
            let (q2x, q2y) = pt(0.58, 0.60);
            let (q3x, q3y) = pt(0.38, 0.60);
            let (q4x, q4y) = pt(0.38, 0.40);
            let thin = stroke * 0.9;
            push_segment(out, clip_rect, top_x, top_y, q1x, q1y, thin, col);
            push_segment(out, clip_rect, q1x, q1y, right_x, right_y, thin, col);
            push_segment(out, clip_rect, right_x, right_y, q2x, q2y, thin, col);
            push_segment(out, clip_rect, q2x, q2y, bot_x, bot_y, thin, col);
            push_segment(out, clip_rect, bot_x, bot_y, q3x, q3y, thin, col);
            push_segment(out, clip_rect, q3x, q3y, left_x, left_y, thin, col);
            push_segment(out, clip_rect, left_x, left_y, q4x, q4y, thin, col);
            push_segment(out, clip_rect, q4x, q4y, top_x, top_y, thin, col);
            let (dx, dy) = pt(0.84, 0.18);
            push_circle(out, clip_rect, dx, dy, stroke * 0.52, col);
        }
        IconKind::Settings => {
            let cx = ox + s * 0.5;
            let cy = oy + s * 0.5;
            let inner_d = s * 0.28;
            push_outline_rect(
                out,
                clip_rect,
                [cx - inner_d * 0.5, cy - inner_d * 0.5, inner_d, inner_d],
                [inner_d * 0.5; 4],
                stroke,
                col,
            );
            let ring_d = s * 0.58;
            push_outline_rect(
                out,
                clip_rect,
                [cx - ring_d * 0.5, cy - ring_d * 0.5, ring_d, ring_d],
                [ring_d * 0.5; 4],
                stroke,
                col,
            );
            let r0 = s * 0.29;
            let r1 = s * 0.40;
            for i in 0..8 {
                let a = (i as f32) * FRAC_PI_4;
                push_segment(
                    out,
                    clip_rect,
                    cx + a.cos() * r0,
                    cy + a.sin() * r0,
                    cx + a.cos() * r1,
                    cy + a.sin() * r1,
                    stroke * 0.95,
                    col,
                );
            }
        }
        IconKind::Folder => {
            let (p0x, p0y) = pt(0.12, 0.24);
            let (p1x, p1y) = pt(0.40, 0.24);
            let (p2x, p2y) = pt(0.48, 0.34);
            let (p3x, p3y) = pt(0.88, 0.34);
            let (p4x, p4y) = pt(0.88, 0.78);
            let (p5x, p5y) = pt(0.12, 0.78);
            push_segment(out, clip_rect, p0x, p0y, p1x, p1y, stroke, col);
            push_segment(out, clip_rect, p1x, p1y, p2x, p2y, stroke, col);
            push_segment(out, clip_rect, p2x, p2y, p3x, p3y, stroke, col);
            push_segment(out, clip_rect, p3x, p3y, p4x, p4y, stroke, col);
            push_segment(out, clip_rect, p4x, p4y, p5x, p5y, stroke, col);
            push_segment(out, clip_rect, p5x, p5y, p0x, p0y, stroke, col);
        }
        IconKind::GitBranch => {
            let node_d = s * 0.20;
            let (tx, ty) = pt(0.28, 0.24);
            let (bx_pt, by_pt) = pt(0.28, 0.76);
            let (rx, ry) = pt(0.72, 0.32);
            let (mx, my) = pt(0.28, 0.62);
            let (kx, ky) = pt(0.56, 0.56);
            push_segment(out, clip_rect, tx, ty + node_d * 0.5, bx_pt, by_pt - node_d * 0.5, stroke, col);
            push_segment(out, clip_rect, mx, my, kx, ky, stroke, col);
            push_segment(out, clip_rect, kx, ky, rx, ry + node_d * 0.5, stroke, col);
            push_outline_rect(
                out,
                clip_rect,
                [tx - node_d * 0.5, ty - node_d * 0.5, node_d, node_d],
                [node_d * 0.5; 4],
                stroke,
                col,
            );
            push_outline_rect(
                out,
                clip_rect,
                [bx_pt - node_d * 0.5, by_pt - node_d * 0.5, node_d, node_d],
                [node_d * 0.5; 4],
                stroke,
                col,
            );
            push_outline_rect(
                out,
                clip_rect,
                [rx - node_d * 0.5, ry - node_d * 0.5, node_d, node_d],
                [node_d * 0.5; 4],
                stroke,
                col,
            );
        }
        IconKind::Bolt => {
            let (p0x, p0y) = pt(0.54, 0.12);
            let (p1x, p1y) = pt(0.22, 0.54);
            let (p2x, p2y) = pt(0.50, 0.54);
            let (p3x, p3y) = pt(0.46, 0.88);
            let (p4x, p4y) = pt(0.78, 0.46);
            let (p5x, p5y) = pt(0.50, 0.46);
            push_segment(out, clip_rect, p0x, p0y, p1x, p1y, stroke, col);
            push_segment(out, clip_rect, p1x, p1y, p2x, p2y, stroke, col);
            push_segment(out, clip_rect, p2x, p2y, p3x, p3y, stroke, col);
            push_segment(out, clip_rect, p3x, p3y, p4x, p4y, stroke, col);
            push_segment(out, clip_rect, p4x, p4y, p5x, p5y, stroke, col);
            push_segment(out, clip_rect, p5x, p5y, p0x, p0y, stroke, col);
        }
        IconKind::Sun => {
            let cx = ox + s * 0.5;
            let cy = oy + s * 0.5;
            let core_d = s * 0.36;
            push_outline_rect(
                out,
                clip_rect,
                [cx - core_d * 0.5, cy - core_d * 0.5, core_d, core_d],
                [core_d * 0.5; 4],
                stroke,
                col,
            );
            let ray_r0 = s * 0.31;
            let ray_r1 = s * 0.43;
            for i in 0..8 {
                let a = (i as f32) * FRAC_PI_4;
                push_segment(
                    out,
                    clip_rect,
                    cx + a.cos() * ray_r0,
                    cy + a.sin() * ray_r0,
                    cx + a.cos() * ray_r1,
                    cy + a.sin() * ray_r1,
                    stroke * 0.9,
                    col,
                );
            }
        }
        IconKind::Moon => {
            let cx = ox + s * 0.50;
            let cy = oy + s * 0.50;
            let radius = s * 0.34;
            push_arc(out, clip_rect, cx, cy, radius, 0.35, 4.55, stroke, col);
            let icx = ox + s * 0.64;
            let icy = oy + s * 0.36;
            let ir = s * 0.25;
            push_arc(out, clip_rect, icx, icy, ir, 1.35, 3.35, stroke * 0.9, col);
        }
        IconKind::Refresh => {
            let cx = ox + s * 0.5;
            let cy = oy + s * 0.5;
            let radius = s * 0.34;
            let start = 0.65_f32;
            let end = 5.45_f32;
            push_arc(out, clip_rect, cx, cy, radius, start, end, stroke, col);
            let tip_x = cx + end.cos() * radius;
            let tip_y = cy + end.sin() * radius;
            let head = s * 0.22;
            push_segment(out, clip_rect, tip_x, tip_y, tip_x - head, tip_y + s * 0.01, stroke, col);
            push_segment(out, clip_rect, tip_x, tip_y, tip_x + s * 0.01, tip_y - head, stroke, col);
        }
        IconKind::RotateCcw => {
            let cx = ox + s * 0.5;
            let cy = oy + s * 0.5;
            let radius = s * 0.33;
            let start = 3.85_f32;
            let end = 8.95_f32;
            push_arc(out, clip_rect, cx, cy, radius, start, end, stroke, col);
            let tip_x = cx + start.cos() * radius;
            let tip_y = cy + start.sin() * radius;
            push_segment(out, clip_rect, tip_x, tip_y, tip_x + s * 0.17, tip_y - s * 0.02, stroke, col);
            push_segment(out, clip_rect, tip_x, tip_y, tip_x - s * 0.01, tip_y - s * 0.17, stroke, col);
        }
        IconKind::AlertTriangle => {
            let (top_x, top_y) = pt(0.50, 0.16);
            let (bl_x, bl_y) = pt(0.13, 0.82);
            let (br_x, br_y) = pt(0.87, 0.82);
            push_segment(out, clip_rect, top_x, top_y, bl_x, bl_y, stroke, col);
            push_segment(out, clip_rect, top_x, top_y, br_x, br_y, stroke, col);
            push_segment(out, clip_rect, bl_x, bl_y, br_x, br_y, stroke, col);
            let (ex0, ey0) = pt(0.50, 0.40);
            let (ex1, ey1) = pt(0.50, 0.58);
            push_segment(out, clip_rect, ex0, ey0, ex1, ey1, stroke, col);
            let (dx, dy) = pt(0.50, 0.70);
            push_circle(out, clip_rect, dx, dy, stroke * 0.58, col);
        }
        IconKind::Info => {
            let pad = s * 0.12;
            let d = s - pad * 2.0;
            push_outline_rect(
                out,
                clip_rect,
                [ox + pad, oy + pad, d, d],
                [d * 0.5; 4],
                stroke,
                col,
            );
            let (dx, dy) = pt(0.50, 0.33);
            push_circle(out, clip_rect, dx, dy, stroke * 0.58, col);
            let (sx0, sy0) = pt(0.50, 0.46);
            let (sx1, sy1) = pt(0.50, 0.69);
            push_segment(out, clip_rect, sx0, sy0, sx1, sy1, stroke, col);
        }
        IconKind::Terminal => {
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.10, oy + s * 0.18, s * 0.80, s * 0.64],
                [s * 0.10; 4],
                stroke,
                col,
            );
            let (a0, b0) = pt(0.26, 0.38);
            let (a1, b1) = pt(0.40, 0.50);
            let (a2, b2) = pt(0.26, 0.62);
            push_segment(out, clip_rect, a0, b0, a1, b1, stroke, col);
            push_segment(out, clip_rect, a1, b1, a2, b2, stroke, col);
            let (u0, v0) = pt(0.50, 0.62);
            let (u1, v1) = pt(0.70, 0.62);
            push_segment(out, clip_rect, u0, v0, u1, v1, stroke, col);
        }
        IconKind::Layers => {
            let (t0x, t0y) = pt(0.50, 0.18);
            let (t1x, t1y) = pt(0.84, 0.34);
            let (t2x, t2y) = pt(0.50, 0.50);
            let (t3x, t3y) = pt(0.16, 0.34);
            push_segment(out, clip_rect, t0x, t0y, t1x, t1y, stroke, col);
            push_segment(out, clip_rect, t1x, t1y, t2x, t2y, stroke, col);
            push_segment(out, clip_rect, t2x, t2y, t3x, t3y, stroke, col);
            push_segment(out, clip_rect, t3x, t3y, t0x, t0y, stroke, col);

            let (m0x, m0y) = pt(0.16, 0.52);
            let (m1x, m1y) = pt(0.50, 0.68);
            let (m2x, m2y) = pt(0.84, 0.52);
            push_segment(out, clip_rect, m0x, m0y, m1x, m1y, stroke, col);
            push_segment(out, clip_rect, m1x, m1y, m2x, m2y, stroke, col);

            let (b0x, b0y) = pt(0.16, 0.68);
            let (b1x, b1y) = pt(0.50, 0.84);
            let (b2x, b2y) = pt(0.84, 0.68);
            push_segment(out, clip_rect, b0x, b0y, b1x, b1y, stroke, col);
            push_segment(out, clip_rect, b1x, b1y, b2x, b2y, stroke, col);
        }
        IconKind::Paperclip => {
            let (a0, b0) = pt(0.76, 0.44);
            let (a1, b1) = pt(0.42, 0.78);
            let (c0, d0) = pt(0.24, 0.60);
            let (c1, d1) = pt(0.62, 0.22);
            let (e0, f0) = pt(0.74, 0.34);
            let (e1, f1) = pt(0.44, 0.64);
            let (g0, h0) = pt(0.36, 0.56);
            let (g1, h1) = pt(0.58, 0.34);
            push_segment(out, clip_rect, a0, b0, a1, b1, stroke, col);
            push_segment(out, clip_rect, c0, d0, c1, d1, stroke, col);
            push_segment(out, clip_rect, e0, f0, e1, f1, stroke, col);
            push_segment(out, clip_rect, g0, h0, g1, h1, stroke, col);
            let (bcx, bcy) = pt(0.33, 0.69);
            push_arc(out, clip_rect, bcx, bcy, s * 0.127, FRAC_PI_4, PI + FRAC_PI_4, stroke, col);
            let (tcx, tcy) = pt(0.68, 0.28);
            push_arc(out, clip_rect, tcx, tcy, s * 0.085, -PI * 0.75, FRAC_PI_4, stroke, col);
            let (icx, icy) = pt(0.40, 0.60);
            push_arc(out, clip_rect, icx, icy, s * 0.056, FRAC_PI_4, PI + FRAC_PI_4, stroke, col);
        }
        IconKind::Cpu => {
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.24, oy + s * 0.24, s * 0.52, s * 0.52],
                [s * 0.08; 4],
                stroke,
                col,
            );
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.39, oy + s * 0.39, s * 0.22, s * 0.22],
                [s * 0.03; 4],
                stroke * 0.9,
                col,
            );
            for offset in [0.38_f32, 0.62_f32] {
                let (x0, y0) = pt(offset, 0.12);
                let (x1, y1) = pt(offset, 0.24);
                push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);

                let (x2, y2) = pt(offset, 0.76);
                let (x3, y3) = pt(offset, 0.88);
                push_segment(out, clip_rect, x2, y2, x3, y3, stroke, col);

                let (x4, y4) = pt(0.12, offset);
                let (x5, y5) = pt(0.24, offset);
                push_segment(out, clip_rect, x4, y4, x5, y5, stroke, col);

                let (x6, y6) = pt(0.76, offset);
                let (x7, y7) = pt(0.88, offset);
                push_segment(out, clip_rect, x6, y6, x7, y7, stroke, col);
            }
        }
        IconKind::MessageSquare => {
            let (tlx, tly) = pt(0.14, 0.16);
            let (trx, try_) = pt(0.86, 0.16);
            let (brx, bry) = pt(0.86, 0.68);
            let (mx, my) = pt(0.32, 0.68);
            let (tail_x, tail_y) = pt(0.14, 0.84);
            push_segment(out, clip_rect, tlx, tly, trx, try_, stroke, col);
            push_segment(out, clip_rect, trx, try_, brx, bry, stroke, col);
            push_segment(out, clip_rect, brx, bry, mx, my, stroke, col);
            push_segment(out, clip_rect, mx, my, tail_x, tail_y, stroke, col);
            push_segment(out, clip_rect, tail_x, tail_y, tlx, tly, stroke, col);
        }
        IconKind::Flag => {
            let (px0, py0) = pt(0.22, 0.16);
            let (px1, py1) = pt(0.22, 0.86);
            let (fx0, fy0) = pt(0.22, 0.20);
            let (fx1, fy1) = pt(0.80, 0.20);
            let (fm_x, fm_y) = pt(0.68, 0.38);
            let (fx2, fy2) = pt(0.80, 0.56);
            let (fx3, fy3) = pt(0.22, 0.56);
            push_segment(out, clip_rect, px0, py0, px1, py1, stroke, col);
            push_segment(out, clip_rect, fx0, fy0, fx1, fy1, stroke, col);
            push_segment(out, clip_rect, fx1, fy1, fm_x, fm_y, stroke, col);
            push_segment(out, clip_rect, fm_x, fm_y, fx2, fy2, stroke, col);
            push_segment(out, clip_rect, fx2, fy2, fx3, fy3, stroke, col);
        }
        IconKind::Edit => {
            let (tip_x, tip_y) = pt(0.16, 0.84);
            let (bl_x, bl_y) = pt(0.22, 0.64);
            let (br_x, br_y) = pt(0.36, 0.78);
            let (tl_x, tl_y) = pt(0.66, 0.20);
            let (tr_x, tr_y) = pt(0.80, 0.34);
            push_segment(out, clip_rect, tip_x, tip_y, bl_x, bl_y, stroke, col);
            push_segment(out, clip_rect, bl_x, bl_y, tl_x, tl_y, stroke, col);
            push_segment(out, clip_rect, tl_x, tl_y, tr_x, tr_y, stroke, col);
            push_segment(out, clip_rect, tr_x, tr_y, br_x, br_y, stroke, col);
            push_segment(out, clip_rect, br_x, br_y, tip_x, tip_y, stroke, col);
            let (c0x, c0y) = pt(0.57, 0.29);
            let (c1x, c1y) = pt(0.71, 0.43);
            push_segment(out, clip_rect, c0x, c0y, c1x, c1y, stroke * 0.85, col);
        }
        IconKind::ExternalLink => {
            let (t0x, t0y) = pt(0.48, 0.22);
            let (tlx, tly) = pt(0.18, 0.22);
            let (blx, bly) = pt(0.18, 0.82);
            let (brx, bry) = pt(0.78, 0.82);
            let (r0x, r0y) = pt(0.78, 0.52);
            push_segment(out, clip_rect, t0x, t0y, tlx, tly, stroke, col);
            push_segment(out, clip_rect, tlx, tly, blx, bly, stroke, col);
            push_segment(out, clip_rect, blx, bly, brx, bry, stroke, col);
            push_segment(out, clip_rect, brx, bry, r0x, r0y, stroke, col);

            let (ax0, ay0) = pt(0.46, 0.54);
            let (ax1, ay1) = pt(0.84, 0.16);
            let (h0x, h0y) = pt(0.60, 0.16);
            let (h1x, h1y) = pt(0.84, 0.40);
            push_segment(out, clip_rect, ax0, ay0, ax1, ay1, stroke, col);
            push_segment(out, clip_rect, h0x, h0y, ax1, ay1, stroke, col);
            push_segment(out, clip_rect, ax1, ay1, h1x, h1y, stroke, col);
        }
        IconKind::Activity => {
            let (p0x, p0y) = pt(0.10, 0.50);
            let (p1x, p1y) = pt(0.28, 0.50);
            let (p2x, p2y) = pt(0.40, 0.18);
            let (p3x, p3y) = pt(0.60, 0.82);
            let (p4x, p4y) = pt(0.72, 0.50);
            let (p5x, p5y) = pt(0.90, 0.50);
            push_segment(out, clip_rect, p0x, p0y, p1x, p1y, stroke, col);
            push_segment(out, clip_rect, p1x, p1y, p2x, p2y, stroke, col);
            push_segment(out, clip_rect, p2x, p2y, p3x, p3y, stroke, col);
            push_segment(out, clip_rect, p3x, p3y, p4x, p4y, stroke, col);
            push_segment(out, clip_rect, p4x, p4y, p5x, p5y, stroke, col);
        }
        IconKind::Grid => {
            let cell = s * 0.30;
            let rad = [s * 0.06; 4];
            push_outline_rect(out, clip_rect, [ox + s * 0.14, oy + s * 0.14, cell, cell], rad, stroke, col);
            push_outline_rect(out, clip_rect, [ox + s * 0.56, oy + s * 0.14, cell, cell], rad, stroke, col);
            push_outline_rect(out, clip_rect, [ox + s * 0.14, oy + s * 0.56, cell, cell], rad, stroke, col);
            push_outline_rect(out, clip_rect, [ox + s * 0.56, oy + s * 0.56, cell, cell], rad, stroke, col);
        }
        IconKind::Share => {
            let node_d = s * 0.22;
            let (lx, ly) = pt(0.24, 0.50);
            let (tx, ty) = pt(0.74, 0.24);
            let (bx_pt, by_pt) = pt(0.74, 0.76);
            push_segment(out, clip_rect, lx + s * 0.09, ly - s * 0.05, tx - s * 0.09, ty + s * 0.05, stroke, col);
            push_segment(out, clip_rect, lx + s * 0.09, ly + s * 0.05, bx_pt - s * 0.09, by_pt - s * 0.05, stroke, col);
            push_outline_rect(out, clip_rect, [lx - node_d * 0.5, ly - node_d * 0.5, node_d, node_d], [node_d * 0.5; 4], stroke, col);
            push_outline_rect(out, clip_rect, [tx - node_d * 0.5, ty - node_d * 0.5, node_d, node_d], [node_d * 0.5; 4], stroke, col);
            push_outline_rect(out, clip_rect, [bx_pt - node_d * 0.5, by_pt - node_d * 0.5, node_d, node_d], [node_d * 0.5; 4], stroke, col);
        }
        IconKind::Orbit => {
            let cx = ox + s * 0.50;
            let cy = oy + s * 0.50;
            let core_d = s * 0.26;
            push_outline_rect(
                out,
                clip_rect,
                [cx - core_d * 0.5, cy - core_d * 0.5, core_d, core_d],
                [core_d * 0.5; 4],
                stroke,
                col,
            );
            let rx = s * 0.41;
            let ry = s * 0.17;
            let tilt = -0.56_f32;
            let cos_t = tilt.cos();
            let sin_t = tilt.sin();
            let steps = 28;
            let dot_r = stroke * 0.45;
            for i in 0..steps {
                let a = (i as f32 / steps as f32) * TAU;
                let ex = a.cos() * rx;
                let ey = a.sin() * ry;
                let px = cx + ex * cos_t - ey * sin_t;
                let py = cy + ex * sin_t + ey * cos_t;
                push_circle(out, clip_rect, px, py, dot_r, col);
            }
            let ma = 0.55_f32;
            let mx = cx + (ma.cos() * rx) * cos_t - (ma.sin() * ry) * sin_t;
            let my = cy + (ma.cos() * rx) * sin_t + (ma.sin() * ry) * cos_t;
            push_circle(out, clip_rect, mx, my, stroke * 0.95, col);
        }
        IconKind::Database => {
            let cx = ox + s * 0.50;
            let rx = s * 0.34;
            let ry = s * 0.11;
            push_ellipse_arc(out, clip_rect, cx, oy + s * 0.24, rx, ry, 0.0, TAU, stroke, col);
            push_ellipse_arc(out, clip_rect, cx, oy + s * 0.50, rx, ry, 0.0, PI, stroke, col);
            push_ellipse_arc(out, clip_rect, cx, oy + s * 0.76, rx, ry, 0.0, PI, stroke, col);
            push_segment(out, clip_rect, cx - rx, oy + s * 0.24, cx - rx, oy + s * 0.76, stroke, col);
            push_segment(out, clip_rect, cx + rx, oy + s * 0.24, cx + rx, oy + s * 0.76, stroke, col);
        }
        IconKind::Eye | IconKind::EyeOff => {
            let cx = ox + s * 0.50;
            let cy = oy + s * 0.50;
            push_ellipse_arc(out, clip_rect, cx, cy, s * 0.42, s * 0.26, 0.0, TAU, stroke, col);
            let pupil = s * 0.22;
            push_outline_rect(
                out,
                clip_rect,
                [cx - pupil * 0.5, cy - pupil * 0.5, pupil, pupil],
                [pupil * 0.5; 4],
                stroke,
                col,
            );
            if icon == IconKind::EyeOff {
                let (x0, y0) = (ox + s * 0.14, oy + s * 0.14);
                let (x1, y1) = (ox + s * 0.86, oy + s * 0.86);
                push_segment(out, clip_rect, x0, y0, x1, y1, stroke, col);
            }
        }
        IconKind::Lock => {
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.18, oy + s * 0.44, s * 0.64, s * 0.42],
                [s * 0.09; 4],
                stroke,
                col,
            );
            let scx = ox + s * 0.50;
            let scy = oy + s * 0.32;
            let sr = s * 0.17;
            push_arc(out, clip_rect, scx, scy, sr, PI, TAU, stroke, col);
            push_segment(out, clip_rect, scx - sr, scy, scx - sr, oy + s * 0.45, stroke, col);
            push_segment(out, clip_rect, scx + sr, scy, scx + sr, oy + s * 0.45, stroke, col);
            push_circle(out, clip_rect, scx, oy + s * 0.65, stroke * 0.58, col);
        }
        IconKind::Clock => {
            let pad = s * 0.12;
            let d = s - pad * 2.0;
            push_outline_rect(
                out,
                clip_rect,
                [ox + pad, oy + pad, d, d],
                [d * 0.5; 4],
                stroke,
                col,
            );
            let (cx, cy) = pt(0.50, 0.50);
            let (hx, hy) = pt(0.50, 0.28);
            let (mx, my) = pt(0.67, 0.60);
            push_segment(out, clip_rect, hx, hy, cx, cy, stroke, col);
            push_segment(out, clip_rect, cx, cy, mx, my, stroke, col);
        }
        IconKind::Linear => {
            let cx = ox + s * 0.50;
            let cy = oy + s * 0.50;
            let r = s * 0.38;
            push_arc(out, clip_rect, cx, cy, r, -PI * 0.75, FRAC_PI_4, stroke * 1.15, col);
            let (s1x0, s1y0) = pt(0.18, 0.46);
            let (s1x1, s1y1) = pt(0.54, 0.82);
            let (s2x0, s2y0) = pt(0.15, 0.58);
            let (s2x1, s2y1) = pt(0.42, 0.85);
            let (s3x0, s3y0) = pt(0.24, 0.34);
            let (s3x1, s3y1) = pt(0.66, 0.76);
            push_segment(out, clip_rect, s3x0, s3y0, s3x1, s3y1, stroke * 1.05, col);
            push_segment(out, clip_rect, s1x0, s1y0, s1x1, s1y1, stroke * 1.05, col);
            push_segment(out, clip_rect, s2x0, s2y0, s2x1, s2y1, stroke * 1.05, col);
        }
        IconKind::ArrowUpRight => {
            let (a0, b0) = pt(0.28, 0.72);
            let (a1, b1) = pt(0.72, 0.28);
            let (h0, h1) = pt(0.32, 0.28);
            let (v0, v1) = pt(0.72, 0.68);
            push_segment(out, clip_rect, a0, b0, a1, b1, stroke, col);
            push_segment(out, clip_rect, h0, h1, a1, b1, stroke, col);
            push_segment(out, clip_rect, a1, b1, v0, v1, stroke, col);
        }
        IconKind::TicketBacklog => {
            let cx = ox + s * 0.50;
            let cy = oy + s * 0.50;
            let r = s * (5.5 / 16.0);
            let ring_stroke = (s * (1.5 / 16.0)).max(1.25 * scale);
            for idx in 0..6 {
                let start = idx as f32 * (TAU / 6.0) + 0.14;
                let end = start + (TAU / 6.0) * 0.42;
                push_arc(out, clip_rect, cx, cy, r, start, end, ring_stroke, col);
            }
        }
        IconKind::TicketTodo => {
            let ring_stroke = (s * (1.5 / 16.0)).max(1.25 * scale);
            let pad = s * (1.75 / 16.0);
            let d = s - pad * 2.0;
            push_outline_rect(
                out,
                clip_rect,
                [ox + pad, oy + pad, d, d],
                [d * 0.5; 4],
                ring_stroke,
                col,
            );
        }
        IconKind::TicketInReview => {
            let ring_stroke = (s * (1.5 / 16.0)).max(1.25 * scale);
            let pad = s * (1.75 / 16.0);
            let d = s - pad * 2.0;
            push_outline_rect(
                out,
                clip_rect,
                [ox + pad, oy + pad, d, d],
                [d * 0.5; 4],
                ring_stroke,
                col,
            );
            let cx = ox + s * 0.50;
            let cy = oy + s * 0.50;
            let r_pie = s * (3.55 / 16.0);
            let dot_t = (s * 0.065).max(1.0);
            let dot_r = dot_t * 0.5;
            let outer_r = (r_pie - dot_r).max(dot_r);
            let mut r_cur = outer_r;
            while r_cur >= dot_r {
                let inset = (dot_r / r_cur).min(0.45);
                let a0 = -PI * 0.5 + inset;
                let a1 = PI - inset;
                if a1 > a0 {
                    push_arc(out, clip_rect, cx, cy, r_cur, a0, a1, dot_t, col);
                }
                r_cur -= dot_t * 0.72;
            }
            push_segment(out, clip_rect, cx + dot_r, cy, cx + dot_r, cy - outer_r, dot_t, col);
            push_segment(out, clip_rect, cx, cy + dot_r, cx - outer_r, cy + dot_r, dot_t, col);
        }
        IconKind::ListChecks => {
            let (c1x, c1y) = pt(0.14, 0.30);
            let (c1m, c1my) = pt(0.22, 0.38);
            let (c1e, c1ey) = pt(0.36, 0.22);
            push_segment(out, clip_rect, c1x, c1y, c1m, c1my, stroke * 0.9, col);
            push_segment(out, clip_rect, c1m, c1my, c1e, c1ey, stroke * 0.9, col);
            let (c2x, c2y) = pt(0.14, 0.70);
            let (c2m, c2my) = pt(0.22, 0.78);
            let (c2e, c2ey) = pt(0.36, 0.62);
            push_segment(out, clip_rect, c2x, c2y, c2m, c2my, stroke * 0.9, col);
            push_segment(out, clip_rect, c2m, c2my, c2e, c2ey, stroke * 0.9, col);
            let (l1a, l1y) = pt(0.52, 0.28);
            let (l1b, _) = pt(0.86, 0.28);
            let (l2a, l2y) = pt(0.52, 0.52);
            let (l2b, _) = pt(0.86, 0.52);
            let (l3a, l3y) = pt(0.52, 0.76);
            let (l3b, _) = pt(0.86, 0.76);
            push_segment(out, clip_rect, l1a, l1y, l1b, l1y, stroke * 0.9, col);
            push_segment(out, clip_rect, l2a, l2y, l2b, l2y, stroke * 0.9, col);
            push_segment(out, clip_rect, l3a, l3y, l3b, l3y, stroke * 0.9, col);
        }
        IconKind::GitCompare => {
            let r = s * 0.125;
            let (x1, y1) = pt(0.26, 0.26);
            let (x2, y2) = pt(0.74, 0.74);
            push_outline_rect(out, clip_rect, [x1 - r, y1 - r, r * 2.0, r * 2.0], [r; 4], stroke * 0.9, col);
            push_outline_rect(out, clip_rect, [x2 - r, y2 - r, r * 2.0, r * 2.0], [r; 4], stroke * 0.9, col);
            let (tr_x, tr_y) = pt(0.74, 0.26);
            let (bl_x, bl_y) = pt(0.26, 0.74);
            push_segment(out, clip_rect, ox + s * 0.52, tr_y, tr_x, tr_y, stroke * 0.9, col);
            push_segment(out, clip_rect, tr_x, tr_y, tr_x, y2 - r, stroke * 0.9, col);
            push_segment(out, clip_rect, bl_x, y1 + r, bl_x, bl_y, stroke * 0.9, col);
            push_segment(out, clip_rect, bl_x, bl_y, ox + s * 0.48, bl_y, stroke * 0.9, col);
        }
        IconKind::Play => {
            let (a0, b0) = pt(0.28, 0.18);
            let (a1, b1) = pt(0.80, 0.50);
            let (a2, b2) = pt(0.28, 0.82);
            push_segment(out, clip_rect, a0, b0, a1, b1, stroke, col);
            push_segment(out, clip_rect, a1, b1, a2, b2, stroke, col);
            push_segment(out, clip_rect, a2, b2, a0, b0, stroke, col);
        }
        IconKind::FileText => {
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.20, oy + s * 0.12, s * 0.60, s * 0.76],
                [s * 0.08; 4],
                stroke * 0.9,
                col,
            );
            let (l1a, l1y) = pt(0.34, 0.42);
            let (l1b, _) = pt(0.66, 0.42);
            let (l2a, l2y) = pt(0.34, 0.58);
            let (l2b, _) = pt(0.66, 0.58);
            let (l3a, l3y) = pt(0.34, 0.72);
            let (l3b, _) = pt(0.54, 0.72);
            push_segment(out, clip_rect, l1a, l1y, l1b, l1y, stroke * 0.85, col);
            push_segment(out, clip_rect, l2a, l2y, l2b, l2y, stroke * 0.85, col);
            push_segment(out, clip_rect, l3a, l3y, l3b, l3y, stroke * 0.85, col);
        }
        IconKind::Filter => {
            let (t0, ty) = pt(0.14, 0.28);
            let (t1, _) = pt(0.86, 0.28);
            let (m0, my) = pt(0.26, 0.52);
            let (m1, _) = pt(0.74, 0.52);
            let (b0, by) = pt(0.39, 0.76);
            let (b1, _) = pt(0.61, 0.76);
            push_segment(out, clip_rect, t0, ty, t1, ty, stroke, col);
            push_segment(out, clip_rect, m0, my, m1, my, stroke, col);
            push_segment(out, clip_rect, b0, by, b1, by, stroke, col);
        }
        IconKind::Pause => {
            let w = (s * 0.16).max(1.5 * scale);
            let h = s * 0.62;
            let y = oy + s * 0.19;
            let r = (w * 0.25).max(0.5);
            push_rect(out, clip_rect, [ox + s * 0.25, y, w, h], [r; 4], col);
            push_rect(out, clip_rect, [ox + s * 0.59, y, w, h], [r; 4], col);
        }
        IconKind::Trash2 => {
            let (l0, ly) = pt(0.16, 0.26);
            let (l1, _) = pt(0.84, 0.26);
            push_segment(out, clip_rect, l0, ly, l1, ly, stroke * 0.9, col);
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.36, oy + s * 0.12, s * 0.28, s * 0.14],
                [s * 0.04; 4],
                stroke * 0.85,
                col,
            );
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.24, oy + s * 0.26, s * 0.52, s * 0.60],
                [s * 0.07; 4],
                stroke * 0.9,
                col,
            );
            let (b1x, b1y0) = pt(0.42, 0.42);
            let (_, b1y1) = pt(0.42, 0.70);
            let (b2x, b2y0) = pt(0.58, 0.42);
            let (_, b2y1) = pt(0.58, 0.70);
            push_segment(out, clip_rect, b1x, b1y0, b1x, b1y1, stroke * 0.8, col);
            push_segment(out, clip_rect, b2x, b2y0, b2x, b2y1, stroke * 0.8, col);
        }
        IconKind::History => {
            let cx = ox + s * 0.52;
            let cy = oy + s * 0.50;
            let r = s * 0.36;
            push_arc(out, clip_rect, cx, cy, r, -PI * 0.85, PI * 0.85, stroke * 0.9, col);
            let (ax, ay) = pt(0.16, 0.36);
            push_segment(out, clip_rect, ax, ay, ax, ay - s * 0.18, stroke * 0.9, col);
            push_segment(out, clip_rect, ax, ay, ax + s * 0.18, ay, stroke * 0.9, col);
            push_segment(out, clip_rect, cx, cy, cx, cy - s * 0.20, stroke * 0.85, col);
            push_segment(out, clip_rect, cx, cy, cx + s * 0.16, cy + s * 0.10, stroke * 0.85, col);
        }
        IconKind::GitMerge => {
            let r = s * 0.13;
            let (x1, y1) = pt(0.28, 0.24);
            let (x2, y2) = pt(0.72, 0.74);
            push_outline_rect(out, clip_rect, [x1 - r, y1 - r, r * 2.0, r * 2.0], [r; 4], stroke * 0.9, col);
            push_outline_rect(out, clip_rect, [x2 - r, y2 - r, r * 2.0, r * 2.0], [r; 4], stroke * 0.9, col);
            push_segment(out, clip_rect, x1, y1 + r, x1, oy + s * 0.86, stroke * 0.9, col);
            push_arc(
                out,
                clip_rect,
                x1 + (x2 - x1),
                y1 + r,
                (x2 - x1) * 0.85,
                PI * 0.5,
                PI,
                stroke * 0.9,
                col,
            );
        }
        IconKind::Hourglass => {
            let (t0, ty) = pt(0.22, 0.14);
            let (t1, _) = pt(0.78, 0.14);
            let (b0, by) = pt(0.22, 0.86);
            let (b1, _) = pt(0.78, 0.86);
            let (cx, cy) = pt(0.50, 0.50);
            push_segment(out, clip_rect, t0, ty, t1, ty, stroke * 0.9, col);
            push_segment(out, clip_rect, b0, by, b1, by, stroke * 0.9, col);
            push_segment(out, clip_rect, ox + s * 0.28, ty, cx, cy, stroke * 0.85, col);
            push_segment(out, clip_rect, ox + s * 0.72, ty, cx, cy, stroke * 0.85, col);
            push_segment(out, clip_rect, cx, cy, ox + s * 0.28, by, stroke * 0.85, col);
            push_segment(out, clip_rect, cx, cy, ox + s * 0.72, by, stroke * 0.85, col);
        }
        IconKind::User => {
            let cx = ox + s * 0.50;
            let hr = s * 0.17;
            let hy = oy + s * 0.31;
            push_outline_rect(out, clip_rect, [cx - hr, hy - hr, hr * 2.0, hr * 2.0], [hr; 4], stroke * 0.9, col);
            push_arc(out, clip_rect, cx, oy + s * 0.84, s * 0.28, PI, TAU, stroke * 0.9, col);
        }
        IconKind::Tag => {
            let (a0, b0) = pt(0.18, 0.18);
            let (a1, b1) = pt(0.50, 0.18);
            let (a2, b2) = pt(0.84, 0.52);
            let (a3, b3) = pt(0.52, 0.84);
            let (a4, b4) = pt(0.18, 0.50);
            push_segment(out, clip_rect, a0, b0, a1, b1, stroke * 0.85, col);
            push_segment(out, clip_rect, a1, b1, a2, b2, stroke * 0.85, col);
            push_segment(out, clip_rect, a2, b2, a3, b3, stroke * 0.85, col);
            push_segment(out, clip_rect, a3, b3, a4, b4, stroke * 0.85, col);
            push_segment(out, clip_rect, a4, b4, a0, b0, stroke * 0.85, col);
            push_circle(out, clip_rect, ox + s * 0.34, oy + s * 0.34, stroke * 0.55, col);
        }
        IconKind::Ticket => {
            push_outline_rect(
                out,
                clip_rect,
                [ox + s * 0.12, oy + s * 0.24, s * 0.76, s * 0.52],
                [s * 0.09; 4],
                stroke * 0.9,
                col,
            );
            let (dx, dy0) = pt(0.54, 0.34);
            let (_, dy1) = pt(0.54, 0.44);
            let (_, dy2) = pt(0.54, 0.56);
            let (_, dy3) = pt(0.54, 0.66);
            push_segment(out, clip_rect, dx, dy0, dx, dy1, stroke * 0.8, col);
            push_segment(out, clip_rect, dx, dy2, dx, dy3, stroke * 0.8, col);
        }
        IconKind::SlidersHorizontal => {
            let (l0, y1) = pt(0.14, 0.30);
            let (l1, _) = pt(0.86, 0.30);
            let (_, y2) = pt(0.14, 0.70);
            let r = s * 0.10;
            push_segment(out, clip_rect, l0, y1, l1, y1, stroke * 0.85, col);
            push_segment(out, clip_rect, l0, y2, l1, y2, stroke * 0.85, col);
            push_circle(out, clip_rect, ox + s * 0.36, y1, r, col);
            push_circle(out, clip_rect, ox + s * 0.64, y2, r, col);
        }
    }
}

fn push_rect(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    bounds: [f32; 4],
    radii: [f32; 4],
    color: [f32; 4],
) {
    out.push(QuadInstance {
        bounds,
        clip_rect,
        corner_radii: radii,
        bg_color: color,
        border_color: [0.0; 4],
        params: [0.0, 0.0, 0.0, 0.0],
        uv_rect: [0.0; 4],
    });
}

fn push_outline_rect(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    bounds: [f32; 4],
    radii: [f32; 4],
    border_width: f32,
    border_color: [f32; 4],
) {
    out.push(QuadInstance {
        bounds,
        clip_rect,
        corner_radii: radii,
        bg_color: [0.0; 4],
        border_color,
        params: [border_width, 0.0, 0.0, 0.0],
        uv_rect: [0.0; 4],
    });
}

fn push_circle(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    cx: f32,
    cy: f32,
    r: f32,
    color: [f32; 4],
) {
    let d = r * 2.0;
    push_rect(out, clip_rect, [cx - r, cy - r, d, d], [r; 4], color);
}

#[allow(clippy::too_many_arguments)]
fn push_segment(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    color: [f32; 4],
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let r = thickness * 0.5;
    if dy.abs() < 0.05 {
        let min_x = x0.min(x1) - r;
        let len = dx.abs() + thickness;
        push_rect(out, clip_rect, [min_x, y0 - r, len, thickness], [r; 4], color);
        return;
    }
    if dx.abs() < 0.05 {
        let min_y = y0.min(y1) - r;
        let len = dy.abs() + thickness;
        push_rect(out, clip_rect, [x0 - r, min_y, thickness, len], [r; 4], color);
        return;
    }
    let dist = (dx * dx + dy * dy).sqrt();
    let step = (thickness * 0.35).max(0.65);
    let count = ((dist / step).ceil() as usize).max(1);
    for i in 0..=count {
        let t = i as f32 / count as f32;
        push_circle(out, clip_rect, x0 + dx * t, y0 + dy * t, r, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn push_arc(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    cx: f32,
    cy: f32,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    thickness: f32,
    color: [f32; 4],
) {
    let arc_len = (end_angle - start_angle).abs() * radius;
    let step = (thickness * 0.35).max(0.75);
    let steps = ((arc_len / step).ceil() as usize).clamp(4, 36);
    let r = thickness * 0.5;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_angle + (end_angle - start_angle) * t;
        push_circle(out, clip_rect, cx + a.cos() * radius, cy + a.sin() * radius, r, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn push_ellipse_arc(
    out: &mut Vec<QuadInstance>,
    clip_rect: [f32; 4],
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    start_angle: f32,
    end_angle: f32,
    thickness: f32,
    color: [f32; 4],
) {
    let approx_len = (end_angle - start_angle).abs() * rx.max(ry);
    let step = (thickness * 0.40).max(0.8);
    let steps = ((approx_len / step).ceil() as usize).clamp(8, 32);
    let r = thickness * 0.5;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = start_angle + (end_angle - start_angle) * t;
        push_circle(out, clip_rect, cx + a.cos() * rx, cy + a.sin() * ry, r, color);
    }
}
