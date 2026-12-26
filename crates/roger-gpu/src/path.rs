//! Antialiased vector paths.
//!
//! Strokes become one instance per flattened segment, shaded by distance to the segment.
//! Neighbours split each joint along its bisector so translucent strokes never blend twice.
//! Fills are tessellated by lyon and given a one pixel feathered edge.

use crate::QuadInstance;
use lyon_tessellation::geom::{CubicBezierSegment, QuadraticBezierSegment};
use lyon_tessellation::math::{point, Point};
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};
use roger_core::{Color, PathSegment, Stroke, Transform, VectorPath};

const TOLERANCE: f32 = 0.12;
const FEATHER: f32 = 1.0;

pub(crate) const KIND_SEGMENT: f32 = 8.0;
pub(crate) const KIND_TRIANGLE: f32 = 9.0;

struct Contour {
    points: Vec<Point>,
    closed: bool,
}

pub(crate) fn emit_path(
    instances: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    to_px: Transform,
    path: &VectorPath,
    fill: Option<Color>,
    stroke: Option<Stroke>,
) {
    let contours = flatten(path, to_px);
    if let Some(color) = fill.filter(|c| c.a > 0.0) {
        emit_fill(instances, clip, &contours, color);
    }
    if let Some(stroke) = stroke.filter(|s| s.color.a > 0.0 && s.width > 0.0) {
        let half = stroke.width * to_px.scale * 0.5;
        for contour in &contours {
            match stroke.dash {
                Some((on, off)) if on > 0.0 && off > 0.0 => {
                    for dash in dashes(contour, on * to_px.scale, off * to_px.scale) {
                        emit_stroke(instances, clip, &dash, half, true, stroke.color);
                    }
                }
                _ => emit_stroke(instances, clip, contour, half, false, stroke.color),
            }
        }
    }
}

fn flatten(path: &VectorPath, to_px: Transform) -> Vec<Contour> {
    let map = |p: roger_core::Point| {
        let q = to_px.apply(p);
        point(q.x, q.y)
    };
    let mut out: Vec<Contour> = Vec::new();
    let mut open = false;
    for segment in &path.segments {
        if let PathSegment::Move(p) = segment {
            out.push(Contour {
                points: vec![map(*p)],
                closed: false,
            });
            open = true;
            continue;
        }
        let Some(contour) = out.last_mut() else {
            continue;
        };
        if !open {
            // why: after a close, drawing continues from the start of the closed contour.
            let start = contour.points[0];
            out.push(Contour {
                points: vec![start],
                closed: false,
            });
            open = true;
        }
        let Some(contour) = out.last_mut() else {
            continue;
        };
        let from = *contour.points.last().unwrap_or(&point(0.0, 0.0));
        let mut push = |p: Point| {
            if contour.points.last().is_none_or(|l| (*l - p).square_length() > 1e-4) {
                contour.points.push(p);
            }
        };
        match segment {
            PathSegment::Move(_) => {}
            PathSegment::Line(p) => push(map(*p)),
            PathSegment::Quad(c, p) => QuadraticBezierSegment {
                from,
                ctrl: map(*c),
                to: map(*p),
            }
            .for_each_flattened(TOLERANCE, &mut |l| push(l.to)),
            PathSegment::Cubic(a, b, p) => CubicBezierSegment {
                from,
                ctrl1: map(*a),
                ctrl2: map(*b),
                to: map(*p),
            }
            .for_each_flattened(TOLERANCE, &mut |l| push(l.to)),
            PathSegment::Close => {
                contour.closed = true;
                open = false;
            }
        }
    }
    for c in &mut out {
        if c.closed && c.points.len() > 1 {
            let last = c.points[c.points.len() - 1];
            if (last - c.points[0]).square_length() <= 1e-4 {
                c.points.pop();
            }
        }
    }
    out
}

fn dashes(contour: &Contour, on: f32, off: f32) -> Vec<Contour> {
    let mut points = contour.points.clone();
    if contour.closed {
        points.push(points[0]);
    }
    let mut out = Vec::new();
    let mut current = vec![points[0]];
    let mut drawing = true;
    let mut left = on;
    for pair in points.windows(2) {
        let (mut a, b) = (pair[0], pair[1]);
        let mut len = (b - a).length();
        while len > left {
            let cut = a + (b - a) * (left / len);
            if drawing {
                current.push(cut);
                out.push(Contour {
                    points: std::mem::take(&mut current),
                    closed: false,
                });
            }
            len -= left;
            a = cut;
            drawing = !drawing;
            left = if drawing { on } else { off };
            if drawing {
                current = vec![cut];
            }
        }
        left -= len;
        if drawing {
            current.push(b);
        }
    }
    if drawing && current.len() > 1 {
        out.push(Contour {
            points: current,
            closed: false,
        });
    }
    out
}

fn emit_stroke(
    instances: &mut Vec<QuadInstance>,
    clip: [f32; 4],
    contour: &Contour,
    half: f32,
    butt: bool,
    color: Color,
) {
    let pts = &contour.points;
    let n = pts.len();
    if n == 1 {
        return;
    }
    let count = if contour.closed && n > 2 { n } else { n - 1 };
    let dir = |i: usize| (pts[(i + 1) % n] - pts[i % n]).normalize();
    let bisector = |before: usize, after: usize| {
        let (u, v) = (dir(before), dir(after));
        let sum = u + v;
        if sum.square_length() < 1e-6 {
            u
        } else {
            sum.normalize()
        }
    };
    let looped = count == n;
    for i in 0..count {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        let start = (i > 0 || looped).then(|| bisector((i + n - 1) % n, i));
        let end = (i + 1 < count || looped).then(|| bisector(i, (i + 1) % n));
        let start = start.map_or([0.0; 2], |v| [v.x, v.y]);
        let end = end.map_or([0.0; 2], |v| [v.x, v.y]);
        instances.push(QuadInstance {
            bounds: [a.x, a.y, b.x, b.y],
            clip_rect: clip,
            corner_radii: [start[0], start[1], end[0], end[1]],
            bg_color: color.to_array(),
            border_color: [0.0; 4],
            params: [half, f32::from(u8::from(butt)), KIND_SEGMENT, 0.0],
            uv_rect: [0.0; 4],
        });
    }
}

fn triangle(p: [Point; 3], coverage: [f32; 3], clip: [f32; 4], color: Color) -> QuadInstance {
    QuadInstance {
        bounds: [p[0].x, p[0].y, p[1].x, p[1].y],
        clip_rect: clip,
        corner_radii: [p[2].x, p[2].y, 0.0, 0.0],
        bg_color: color.to_array(),
        border_color: [coverage[0], coverage[1], coverage[2], 0.0],
        params: [0.0, 0.0, KIND_TRIANGLE, 0.0],
        uv_rect: [0.0; 4],
    }
}

fn emit_fill(instances: &mut Vec<QuadInstance>, clip: [f32; 4], contours: &[Contour], color: Color) {
    let mut builder = Path::builder();
    for c in contours.iter().filter(|c| c.points.len() > 2) {
        builder.begin(c.points[0]);
        for p in &c.points[1..] {
            builder.line_to(*p);
        }
        builder.end(true);
    }
    let path = builder.build();
    let mut mesh: VertexBuffers<Point, u32> = VertexBuffers::new();
    let options = FillOptions::tolerance(TOLERANCE).with_fill_rule(FillRule::NonZero);
    let tessellated = FillTessellator::new().tessellate_path(
        &path,
        &options,
        &mut BuffersBuilder::new(&mut mesh, |v: FillVertex| v.position()),
    );
    if tessellated.is_err() {
        // why: only non-finite coordinates get here, and there is nothing sensible to draw.
        return;
    }
    for t in mesh.indices.as_chunks::<3>().0 {
        let p = t.map(|i| mesh.vertices[i as usize]);
        instances.push(triangle(p, [1.0; 3], clip, color));
    }

    for c in contours.iter().filter(|c| c.points.len() > 2) {
        let n = c.points.len();
        let normal = |i: usize| {
            let d = (c.points[(i + 1) % n] - c.points[i % n]).normalize();
            lyon_tessellation::math::vector(-d.y, d.x)
        };
        let mid = c.points[0].lerp(c.points[1], 0.5);
        let side = if winding(contours, mid + normal(0) * 0.05) == 0 {
            FEATHER
        } else {
            -FEATHER
        };
        for i in 0..n {
            let (a, b) = (c.points[i], c.points[(i + 1) % n]);
            let out = normal(i) * side;
            instances.push(triangle([a, b, a + out], [1.0, 1.0, 0.0], clip, color));
            instances.push(triangle([b, b + out, a + out], [1.0, 0.0, 0.0], clip, color));
        }
    }
}

fn winding(contours: &[Contour], p: Point) -> i32 {
    let mut total = 0;
    for c in contours.iter().filter(|c| c.points.len() > 2) {
        for i in 0..c.points.len() {
            let (a, b) = (c.points[i], c.points[(i + 1) % c.points.len()]);
            let left = (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y);
            if a.y <= p.y && b.y > p.y && left > 0.0 {
                total += 1;
            } else if a.y > p.y && b.y <= p.y && left < 0.0 {
                total -= 1;
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::Point as P;

    fn emit(path: &VectorPath, fill: Option<Color>, stroke: Option<Stroke>) -> Vec<QuadInstance> {
        let mut out = Vec::new();
        emit_path(
            &mut out,
            [0.0, 0.0, 100.0, 100.0],
            Transform::IDENTITY,
            path,
            fill,
            stroke,
        );
        out
    }

    #[test]
    fn dashes_split_a_line_into_runs() {
        let line = VectorPath::polyline([P::new(0.0, 0.0), P::new(20.0, 0.0)]);
        let stroke = Stroke {
            dash: Some((4.0, 4.0)),
            ..Stroke::new(1.0, Color::WHITE)
        };
        let got: Vec<_> = emit(&line, None, Some(stroke))
            .iter()
            .map(|q| (q.bounds[0].round(), q.bounds[2].round()))
            .collect();
        assert_eq!(got, [(0.0, 4.0), (8.0, 12.0), (16.0, 20.0)]);
    }

    #[test]
    fn closed_contours_join_and_open_ones_have_free_ends() {
        let tri = VectorPath::polyline([P::new(0.0, 0.0), P::new(10.0, 0.0), P::new(5.0, 8.0)]);
        let open = emit(&tri, None, Some(Stroke::new(2.0, Color::WHITE)));
        assert_eq!(open.len(), 2);
        assert_eq!(open[0].corner_radii[..2], [0.0, 0.0]);
        let closed = emit(&tri.close(), None, Some(Stroke::new(2.0, Color::WHITE)));
        assert_eq!(closed.len(), 3);
        assert!(closed.iter().all(|q| q.corner_radii[0] != 0.0 || q.corner_radii[1] != 0.0));
    }

    #[test]
    fn non_finite_coordinates_do_not_panic() {
        let bad = VectorPath::polyline([P::new(f32::NAN, 0.0), P::new(1.0, 1.0), P::new(2.0, 0.0)]);
        emit(&bad.close(), Some(Color::WHITE), None);
    }
}
