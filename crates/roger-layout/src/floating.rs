//! why: a port of Roger's `src/lib/floating.ts`, whose placement this must match.

use roger_core::{Rect, Size};
use serde::{Deserialize, Serialize};

const EDGE_PADDING: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Side {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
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

pub fn place(anchor: Rect, panel: Size, viewport: Size, want: Placement) -> Placed {
    let inside = |v: f32, size: f32, window: f32| {
        v.min(window - EDGE_PADDING - size)
            .max(EDGE_PADDING)
            .round()
    };
    if matches!(want.side, Side::Left | Side::Right) {
        let right = (viewport.width - anchor.right() - want.offset - EDGE_PADDING).max(0.0);
        let left = (anchor.x - want.offset - EDGE_PADDING).max(0.0);
        let side = match want.side {
            Side::Right if right < panel.width && left > right => Side::Left,
            Side::Left if left < panel.width && right > left => Side::Right,
            side => side,
        };
        let max_height = (viewport.height - EDGE_PADDING * 2.0).max(0.0).floor();
        let height = panel.height.min(max_height);
        let x = match side {
            Side::Right => anchor.right() + want.offset,
            Side::Left => anchor.x - want.offset - panel.width,
            _ => anchor.x,
        };
        let y = match want.align {
            crate::Align::End => anchor.bottom() - height,
            crate::Align::Center => anchor.center().y - height * 0.5,
            crate::Align::Start | crate::Align::Stretch => anchor.y,
        };
        return Placed {
            x: inside(x, panel.width, viewport.width),
            y: inside(y, height, viewport.height),
            max_height,
            side,
        };
    }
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
        _ => (viewport.height - EDGE_PADDING * 2.0).max(0.0),
    }
    .floor();
    let height = panel.height.min(max_height);
    let y = match side {
        Side::Bottom => anchor.bottom() + want.offset,
        Side::Top => anchor.y - want.offset - height,
        _ => anchor.y,
    };
    let x = match want.align {
        crate::Align::End => anchor.right() - panel.width,
        crate::Align::Center => anchor.center().x - panel.width * 0.5,
        crate::Align::Start | crate::Align::Stretch => anchor.x,
    };
    Placed {
        x: inside(x, panel.width, viewport.width),
        y: inside(y, height, viewport.height),
        max_height,
        side,
    }
}
