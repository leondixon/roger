use crate::{
    Border, Color, FontKind, FontWeight, IconKind, Point, Rect, TextAlign, TextStyle,
    UiAction,
};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpanChip {
    pub fill: Color,
    pub border: Option<Border>,
    pub radius: f32,
    pub pad_x: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PillLead {
    Icon {
        kind: IconKind,
        color: Color,
        size: f32,
    },
    Dot {
        color: Color,
        size: f32,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpanPill {
    pub lead: Option<PillLead>,
    pub suffix: String,
    pub suffix_color: Color,
    pub suffix_size: f32,
    pub height: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSpan {
    pub text: String,
    pub font: FontKind,
    pub size: f32,
    pub weight: FontWeight,
    pub color: Color,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub chip: Option<SpanChip>,
    #[serde(default)]
    pub pill: Option<SpanPill>,
    pub action: Option<UiAction>,
    pub href: Option<String>,
    pub hover: Option<String>,
}

impl TextSpan {
    pub fn new(text: impl Into<String>, style: &TextStyle) -> Self {
        Self {
            text: text.into(),
            font: style.font,
            size: style.size,
            weight: style.weight,
            color: style.color,
            italic: false,
            underline: false,
            strike: false,
            chip: None,
            pill: None,
            action: None,
            href: None,
            hover: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RichText {
    pub spans: Vec<TextSpan>,
    pub size: f32,
    pub weight: FontWeight,
    pub line_height: f32,
    pub align: TextAlign,
    pub wrap: bool,
}

impl RichText {
    pub fn new(style: &TextStyle, spans: Vec<TextSpan>) -> Self {
        Self {
            spans,
            size: style.size,
            weight: style.weight,
            line_height: style.line_height,
            align: style.align,
            wrap: style.wrap,
        }
    }

    pub fn line_height_px(&self) -> f32 {
        (self.size * self.line_height).max(1.0)
    }

    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BlockBreak {
    #[default]
    Paragraph,
    Line,
    Cell,
}

/// why: `key` must stay the same across frames.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Selectable {
    pub key: String,
    pub brk: BlockBreak,
    pub prefix: String,
    #[serde(default)]
    pub line_prefix: String,
    #[serde(default)]
    pub blank_line: String,
    pub suffix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FaceGlyph {
    pub face: u16,
    pub glyph: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RichGlyph {
    pub ch: char,
    pub shaped: Option<FaceGlyph>,
    pub span: u32,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RichCluster {
    pub range: Range<usize>,
    pub x: f32,
    pub width: f32,
    pub rtl: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RichLine {
    pub range: Range<usize>,
    pub top: f32,
    pub width: f32,
    pub clusters: Vec<RichCluster>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanBox {
    pub span: u32,
    pub rect: Rect,
    pub baseline: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichLayout {
    pub width: f32,
    pub height: f32,
    pub line_height: f32,
    pub lines: Vec<RichLine>,
    pub glyphs: Vec<RichGlyph>,
    pub boxes: Vec<SpanBox>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ObjectFit {
    Fill,
    #[default]
    Contain,
    Cover,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PathSegment {
    Move(Point),
    Line(Point),
    Quad(Point, Point),
    Cubic(Point, Point, Point),
    Close,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VectorPath {
    pub segments: Vec<PathSegment>,
}

impl VectorPath {
    pub fn polyline(points: impl IntoIterator<Item = Point>) -> Self {
        let mut path = Self::default();
        for p in points {
            path = if path.segments.is_empty() {
                path.move_to(p)
            } else {
                path.line_to(p)
            };
        }
        path
    }

    pub fn move_to(mut self, p: Point) -> Self {
        self.segments.push(PathSegment::Move(p));
        self
    }

    pub fn line_to(mut self, p: Point) -> Self {
        self.segments.push(PathSegment::Line(p));
        self
    }

    pub fn quad_to(mut self, ctrl: Point, p: Point) -> Self {
        self.segments.push(PathSegment::Quad(ctrl, p));
        self
    }

    pub fn cubic_to(mut self, c1: Point, c2: Point, p: Point) -> Self {
        self.segments.push(PathSegment::Cubic(c1, c2, p));
        self
    }

    pub fn close(mut self) -> Self {
        self.segments.push(PathSegment::Close);
        self
    }

    /// why: bounds control points, not the curve, so it can be larger than what is drawn.
    pub fn bounds(&self) -> Option<Rect> {
        self.segments
            .iter()
            .flat_map(|segment| match *segment {
                PathSegment::Move(p) | PathSegment::Line(p) => vec![p],
                PathSegment::Quad(c, p) => vec![c, p],
                PathSegment::Cubic(c1, c2, p) => vec![c1, c2, p],
                PathSegment::Close => vec![],
            })
            .map(|p| Rect::new(p.x, p.y, 0.0, 0.0))
            .reduce(|a, b| {
                let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                Rect::new(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y)
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub width: f32,
    pub color: Color,
    pub dash: Option<(f32, f32)>,
}

impl Stroke {
    pub fn new(width: f32, color: Color) -> Self {
        Self {
            width,
            color,
            dash: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        scale: 1.0,
    };

    pub fn new(x: f32, y: f32, scale: f32) -> Self {
        Self { x, y, scale }
    }

    pub fn zoom_at(self, anchor: Point, factor: f32, min: f32, max: f32) -> Self {
        let scale = (self.scale * factor).clamp(min, max);
        let k = scale / self.scale;
        Self {
            x: anchor.x - (anchor.x - self.x) * k,
            y: anchor.y - (anchor.y - self.y) * k,
            scale,
        }
    }

    pub fn then(self, inner: Self) -> Self {
        Self {
            x: self.x + inner.x * self.scale,
            y: self.y + inner.y * self.scale,
            scale: self.scale * inner.scale,
        }
    }

    pub fn apply(self, p: Point) -> Point {
        Point::new(p.x * self.scale + self.x, p.y * self.scale + self.y)
    }

    pub fn invert(self, p: Point) -> Point {
        Point::new((p.x - self.x) / self.scale, (p.y - self.y) / self.scale)
    }

    pub fn apply_rect(self, r: Rect) -> Rect {
        Rect::new(
            r.x * self.scale + self.x,
            r.y * self.scale + self.y,
            r.width * self.scale,
            r.height * self.scale,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_joins_spans_whatever_their_style() {
        let style = TextStyle {
            color: Color::WHITE,
            ..TextStyle::default()
        };
        let text = RichText::new(
            &style,
            vec![
                TextSpan::new("plain ", &style),
                TextSpan {
                    italic: true,
                    ..TextSpan::new("slanted", &style)
                },
            ],
        );
        assert_eq!(text.plain_text(), "plain slanted");
    }

    #[test]
    fn zoom_keeps_the_anchor_still_and_respects_limits() {
        let start = Transform::new(12.0, -7.0, 1.5);
        let anchor = Point::new(200.0, 90.0);
        let before = start.invert(anchor);
        let zoomed = start.zoom_at(anchor, 1.4, 0.2, 4.0);
        let after = zoomed.invert(anchor);
        assert!((before.x - after.x).abs() < 1e-3 && (before.y - after.y).abs() < 1e-3);
        assert_eq!(start.zoom_at(anchor, 100.0, 0.2, 4.0).scale, 4.0);
    }

    #[test]
    fn nested_transforms_compose_outside_in() {
        let outer = Transform::new(10.0, 20.0, 2.0);
        let inner = Transform::new(3.0, 4.0, 0.5);
        let p = Point::new(8.0, 6.0);
        assert_eq!(outer.then(inner).apply(p), outer.apply(inner.apply(p)));
    }
}
