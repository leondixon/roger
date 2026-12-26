//! Places a floating panel next to an anchor. Port of Roger's `src/lib/floating.ts`.

use roger_core::{Rect, Size};
use serde::{Deserialize, Serialize};

const EDGE_PADDING: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Side {
    Top,
    #[default]
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    pub side: Side,
    pub align: crate::Align,
    pub offset: f32,
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            side: Side::Bottom,
            align: crate::Align::Start,
            offset: 6.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub max_height: f32,
    pub side: Side,
}

/// Flips to the other side when the panel doesn't fit and that side has more room, then keeps
/// it inside the window.
pub fn place(anchor: Rect, panel: Size, viewport: Size, want: Placement) -> Placed {
    let below = (viewport.height - anchor.bottom() - want.offset - EDGE_PADDING).max(0.0);
    let above = (anchor.y - want.offset - EDGE_PADDING).max(0.0);
    let side = match want.side {
        Side::Bottom if below < panel.height && above > below => Side::Top,
        Side::Top if above < panel.height && below > above => Side::Bottom,
        side => side,
    };
    let max_height = match side {
        Side::Bottom => below,
        Side::Top => above,
    }
    .floor();
    let height = panel.height.min(max_height);
    let y = match side {
        Side::Bottom => anchor.bottom() + want.offset,
        Side::Top => anchor.y - want.offset - height,
    };
    let x = match want.align {
        crate::Align::End => anchor.right() - panel.width,
        crate::Align::Center => anchor.center().x - panel.width * 0.5,
        crate::Align::Start | crate::Align::Stretch => anchor.x,
    };
    let inside = |v: f32, size: f32, window: f32| {
        v.min(window - EDGE_PADDING - size)
            .max(EDGE_PADDING)
            .round()
    };
    Placed {
        x: inside(x, panel.width, viewport.width),
        y: inside(y, height, viewport.height),
        max_height,
        side,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Align;

    const WINDOW: Size = Size::new(800.0, 600.0);

    #[test]
    fn opens_below_and_aligns_to_the_anchor() {
        let anchor = Rect::new(100.0, 100.0, 80.0, 24.0);
        let p = place(
            anchor,
            Size::new(200.0, 150.0),
            WINDOW,
            Placement::default(),
        );
        assert_eq!((p.x, p.y, p.side), (100.0, 130.0, Side::Bottom));
        let end = Placement {
            align: Align::End,
            ..Placement::default()
        };
        assert_eq!(place(anchor, Size::new(120.0, 50.0), WINDOW, end).x, 60.0);
    }

    #[test]
    fn flips_up_near_the_bottom_and_stays_inside_the_window() {
        let anchor = Rect::new(740.0, 560.0, 40.0, 24.0);
        let p = place(
            anchor,
            Size::new(200.0, 150.0),
            WINDOW,
            Placement::default(),
        );
        assert_eq!(p.side, Side::Top);
        assert_eq!((p.x, p.y), (592.0, 404.0));
    }

    #[test]
    fn limits_height_when_neither_side_fits() {
        let anchor = Rect::new(20.0, 380.0, 40.0, 20.0);
        let p = place(
            anchor,
            Size::new(100.0, 900.0),
            WINDOW,
            Placement::default(),
        );
        assert_eq!(p.side, Side::Top);
        assert_eq!(p.max_height, 366.0);
        assert_eq!(p.y, 8.0);
    }
}
