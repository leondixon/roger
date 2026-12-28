use roger_core::{Edges, Rect};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Direction {
    Row,
    #[default]
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Align {
    Start,
    Center,
    End,
    #[default]
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Dim {
    #[default]
    Auto,
    Px(f32),
    Percent(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct AbsoluteInset {
    pub top: Option<f32>,
    pub right: Option<f32>,
    pub bottom: Option<f32>,
    pub left: Option<f32>,
}

impl AbsoluteInset {
    pub const fn new(
        top: Option<f32>,
        right: Option<f32>,
        bottom: Option<f32>,
        left: Option<f32>,
    ) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    pub const fn tl(top: f32, left: f32) -> Self {
        Self {
            top: Some(top),
            right: None,
            bottom: None,
            left: Some(left),
        }
    }

    pub const fn tr(top: f32, right: f32) -> Self {
        Self {
            top: Some(top),
            right: Some(right),
            bottom: None,
            left: None,
        }
    }

    pub const fn bl(bottom: f32, left: f32) -> Self {
        Self {
            top: None,
            right: None,
            bottom: Some(bottom),
            left: Some(left),
        }
    }

    pub const fn br(bottom: f32, right: f32) -> Self {
        Self {
            top: None,
            right: Some(right),
            bottom: Some(bottom),
            left: None,
        }
    }

    pub const fn fill() -> Self {
        Self {
            top: Some(0.0),
            right: Some(0.0),
            bottom: Some(0.0),
            left: Some(0.0),
        }
    }

    pub const fn bottom_bar(bottom: f32) -> Self {
        Self {
            top: None,
            right: Some(0.0),
            bottom: Some(bottom),
            left: Some(0.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutStyle {
    pub direction: Direction,
    pub width: Dim,
    pub height: Dim,
    pub min_width: Dim,
    pub min_height: Dim,
    pub max_width: Dim,
    pub max_height: Dim,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub gap: f32,
    pub padding: Edges,
    pub margin: Edges,
    pub align_items: Align,
    pub justify_content: Justify,
    pub absolute: Option<Rect>,
    pub inset: Option<AbsoluteInset>,
    pub overflow_clip: bool,
    pub ellipsis: bool,
    #[serde(default)]
    pub max_lines: Option<usize>,
    #[serde(default)]
    pub grid_columns: u16,
    #[serde(default)]
    pub flex_wrap: bool,
}

impl Default for LayoutStyle {
    fn default() -> Self {
        Self {
            direction: Direction::Column,
            width: Dim::Auto,
            height: Dim::Auto,
            min_width: Dim::Auto,
            min_height: Dim::Auto,
            max_width: Dim::Auto,
            max_height: Dim::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            gap: 0.0,
            padding: Edges::zero(),
            margin: Edges::zero(),
            align_items: Align::Stretch,
            justify_content: Justify::Start,
            absolute: None,
            inset: None,
            overflow_clip: false,
            ellipsis: false,
            max_lines: None,
            grid_columns: 0,
            flex_wrap: false,
        }
    }
}

impl LayoutStyle {
    pub fn row() -> Self {
        Self {
            direction: Direction::Row,
            ..Self::default()
        }
    }

    pub fn column() -> Self {
        Self {
            direction: Direction::Column,
            ..Self::default()
        }
    }

    pub fn grid(columns: usize) -> Self {
        Self {
            grid_columns: columns.min(usize::from(u16::MAX)) as u16,
            ..Self::default()
        }
    }

    pub fn direction(mut self, direction: Direction) -> Self {
        self.direction = direction;
        self
    }

    pub fn width(mut self, dim: Dim) -> Self {
        self.width = dim;
        self
    }

    pub fn height(mut self, dim: Dim) -> Self {
        self.height = dim;
        self
    }

    pub fn w(mut self, px: f32) -> Self {
        self.width = Dim::Px(px);
        self
    }

    pub fn h(mut self, px: f32) -> Self {
        self.height = Dim::Px(px);
        self
    }

    pub fn w_full(mut self) -> Self {
        self.width = Dim::Percent(100.0);
        self
    }

    pub fn h_full(mut self) -> Self {
        self.height = Dim::Percent(100.0);
        self
    }

    pub fn min_w(mut self, px: f32) -> Self {
        self.min_width = Dim::Px(px);
        self
    }

    pub fn min_h(mut self, px: f32) -> Self {
        self.min_height = Dim::Px(px);
        self
    }

    pub fn max_w(mut self, px: f32) -> Self {
        self.max_width = Dim::Px(px);
        self
    }

    pub fn max_w_full(mut self) -> Self {
        self.max_width = Dim::Percent(100.0);
        self
    }

    pub fn max_h(mut self, px: f32) -> Self {
        self.max_height = Dim::Px(px);
        self
    }

    pub fn grow(mut self, factor: f32) -> Self {
        self.flex_grow = factor;
        self
    }

    pub fn shrink(mut self, factor: f32) -> Self {
        self.flex_shrink = factor;
        self
    }

    pub fn gap(mut self, px: f32) -> Self {
        self.gap = px;
        self
    }

    pub fn p(mut self, all: f32) -> Self {
        self.padding = Edges::all(all);
        self
    }

    pub fn px(mut self, x: f32) -> Self {
        self.padding.left = x;
        self.padding.right = x;
        self
    }

    pub fn py(mut self, y: f32) -> Self {
        self.padding.top = y;
        self.padding.bottom = y;
        self
    }

    pub fn padding(mut self, edges: Edges) -> Self {
        self.padding = edges;
        self
    }

    pub fn margin(mut self, edges: Edges) -> Self {
        self.margin = edges;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align_items = align;
        self
    }

    pub fn justify(mut self, justify: Justify) -> Self {
        self.justify_content = justify;
        self
    }

    pub fn absolute(mut self, rect: Rect) -> Self {
        self.absolute = Some(rect);
        self.inset = None;
        self
    }

    pub fn pos_absolute(mut self, inset: AbsoluteInset) -> Self {
        self.inset = Some(inset);
        self.absolute = None;
        self
    }

    pub fn wrapping(mut self) -> Self {
        self.flex_wrap = true;
        self
    }

    pub fn clip(mut self) -> Self {
        self.overflow_clip = true;
        self
    }
}
