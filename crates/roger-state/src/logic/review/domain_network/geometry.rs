use roger_core::{Point, Rect};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CubicCurve {
    pub start: Point,
    pub control1: Point,
    pub control2: Point,
    pub end: Point,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuadCurve {
    pub start: Point,
    pub control: Point,
    pub end: Point,
}

impl QuadCurve {
    /// Point halfway along the curve, where its label sits.
    pub fn midpoint(&self) -> Point {
        Point::new(
            0.25 * self.start.x + 0.5 * self.control.x + 0.25 * self.end.x,
            0.25 * self.start.y + 0.5 * self.control.y + 0.25 * self.end.y,
        )
    }
}

pub(super) fn shift(point: Point, by: Point) -> Point {
    Point::new(point.x + by.x, point.y + by.y)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CardSide {
    Left,
    Right,
    Vertical,
}

pub(super) struct CardLink {
    pub curve: CubicCurve,
    pub from_side: CardSide,
    pub to_side: CardSide,
}

/// Curve between two cards. Side ports are preferred whenever the columns differ.
pub(super) fn link_cards(from: Rect, to: Rect) -> CardLink {
    let center = |r: Rect| Point::new(r.x + r.width / 2.0, r.y + r.height / 2.0);
    let (a, b) = (center(from), center(to));
    let (dx, dy) = (b.x - a.x, b.y - a.y);

    if f64::from(dx.abs()) >= f64::from(dy.abs()) * 0.55 {
        let forward = dx >= 0.0;
        let (start_x, end_x, direction) = if forward {
            (from.x + from.width, to.x, 1.0)
        } else {
            (from.x, to.x + to.width, -1.0)
        };
        let spread = ((end_x - start_x).abs() * 0.46).max(44.0) * direction;
        return CardLink {
            curve: CubicCurve {
                start: Point::new(start_x, a.y),
                control1: Point::new(start_x + spread, a.y),
                control2: Point::new(end_x - spread, b.y),
                end: Point::new(end_x, b.y),
            },
            from_side: if forward {
                CardSide::Right
            } else {
                CardSide::Left
            },
            to_side: if forward {
                CardSide::Left
            } else {
                CardSide::Right
            },
        };
    }

    let (start_y, end_y) = if dy >= 0.0 {
        (from.y + from.height, to.y)
    } else {
        (from.y, to.y + to.height)
    };
    let reach = (end_y - start_y) * 0.45;
    CardLink {
        curve: CubicCurve {
            start: Point::new(a.x, start_y),
            control1: Point::new(a.x, start_y + reach),
            control2: Point::new(b.x, end_y - reach),
            end: Point::new(b.x, end_y),
        },
        from_side: CardSide::Vertical,
        to_side: CardSide::Vertical,
    }
}
