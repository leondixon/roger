pub mod editor;
pub mod floating;
pub mod interact;

pub use floating::{Placement, Side};
pub use interact::{EditorSpec, Effects, Interact, LayerSpec, ScrollSpec};

use std::collections::HashMap;
use roger_core::{
    occluders_after, Anchor, Border, Color, CornerRadii, CursorKind, Edges, EscapeStop, FocusGroup,
    FocusStop, FrameInteraction, FrameOutput, GestureRegion, HitRegion, IconKind, LayerKind,
    LayerRegion, NativeAction, NodeId, NodeSpan, ObjectFit, OrbitSceneParams, PaintCommand, PressGuard,
    PaintList, PixelSpriteKind, Point, Rect, RichText, Role, RowWindow, ScrollRegion, Selectable,
    SemanticNode, Shadow, Size, TextMeasurer, TextNode, TextRegion, TextStyle, Transform, UiAction, UiTree, WebContent,
    WebSurface,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use taffy::prelude::TaffyAuto;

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
    pub grid_columns: u16,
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
            grid_columns: 0,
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

    pub fn clip(mut self) -> Self {
        self.overflow_clip = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ElementKind {
    Box,
    Text {
        text: String,
        style: TextStyle,
    },
    Icon {
        icon: IconKind,
        color: Color,
        size: f32,
        #[serde(default)]
        rotation: f32,
    },
    PixelArt {
        sprite: PixelSpriteKind,
        size: f32,
    },
    RadialGlow {
        center_x_frac: f32,
        center_y_frac: f32,
        radius_x: f32,
        radius_y: f32,
        color: Color,
    },
    Orbit25 {
        time_sec: f32,
        active_workers: u32,
        dark_mode: bool,
        accent: Color,
        #[serde(default)]
        scene: OrbitSceneParams,
    },
    Editor(Box<EditorSpec>),
    /// why: children sit beneath the page, so they serve as its loading or fallback content.
    Web {
        id: String,
        content: WebContent,
    },
    RichText {
        text: Arc<RichText>,
        select: Option<Arc<Selectable>>,
    },
    Image {
        source: String,
        natural: Size,
        fit: ObjectFit,
    },
    Drawing {
        commands: Arc<Vec<PaintCommand>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextTracking {
    #[default]
    Inherit,
    Body,
    Normal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Element {
    pub test_id: Option<String>,
    pub role: Role,
    pub label: String,
    pub value: Option<String>,
    pub style: LayoutStyle,
    pub background: Option<Color>,
    pub border: Option<Border>,
    pub radii: CornerRadii,
    pub shadow: Option<Shadow>,
    pub action: Option<UiAction>,
    pub focusable: bool,
    pub focused: bool,
    pub selected: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub cursor: CursorKind,
    #[serde(default)]
    pub transform: Option<Transform>,
    #[serde(default)]
    pub tracking: TextTracking,
    pub kind: ElementKind,
    pub children: Vec<Element>,
    #[serde(default)]
    pub interact: Option<Box<Interact>>,
}

impl Element {
    pub fn container(role: Role) -> Self {
        Self {
            test_id: None,
            role,
            label: String::new(),
            value: None,
            style: LayoutStyle::default(),
            background: None,
            border: None,
            radii: CornerRadii::zero(),
            shadow: None,
            action: None,
            focusable: false,
            focused: false,
            selected: false,
            disabled: false,
            checked: None,
            cursor: CursorKind::Default,
            transform: None,
            tracking: TextTracking::Inherit,
            kind: ElementKind::Box,
            children: Vec::new(),
            interact: None,
        }
    }

    pub fn row(role: Role) -> Self {
        Self::container(role).with_style(LayoutStyle::row())
    }

    pub fn column(role: Role) -> Self {
        Self::container(role).with_style(LayoutStyle::column())
    }

    pub fn text(text: impl Into<String>, style: TextStyle) -> Self {
        let text = text.into();
        let mut el = Self::container(Role::Text);
        el.label = text.clone();
        el.kind = ElementKind::Text { text, style };
        el
    }

    pub fn ellipsis(mut self) -> Self {
        match &mut self.kind {
            ElementKind::Text { style, .. } => {
                style.wrap = false;
                self.style.ellipsis = true;
                self.style.min_width = Dim::Px(0.0);
                self.style.max_width = Dim::Percent(100.0);
                self.style.flex_shrink = 1.0;
            }
            ElementKind::RichText { text, .. } => {
                Arc::make_mut(text).wrap = false;
                self.style.ellipsis = true;
                self.style.min_width = Dim::Px(0.0);
                self.style.max_width = Dim::Percent(100.0);
                self.style.flex_shrink = 1.0;
            }
            _ => {}
        }
        self
    }

    pub fn rich_text(text: RichText) -> Self {
        let mut el = Self::container(Role::Text);
        el.label = text.plain_text();
        el.kind = ElementKind::RichText {
            text: Arc::new(text),
            select: None,
        };
        el
    }

    pub fn image(source: impl Into<String>, natural: Size, fit: ObjectFit) -> Self {
        let mut el = Self::container(Role::Canvas);
        el.kind = ElementKind::Image {
            source: source.into(),
            natural,
            fit,
        };
        el
    }

    /// why: commands take no part in layout, so give the element a size.
    pub fn drawing(commands: Vec<PaintCommand>) -> Self {
        let mut el = Self::container(Role::Canvas);
        el.kind = ElementKind::Drawing {
            commands: Arc::new(commands),
        };
        el
    }

    pub fn with_transform(mut self, transform: Transform) -> Self {
        self.transform = Some(transform);
        self
    }

    pub fn with_selectable(mut self, selectable: Selectable) -> Self {
        if let ElementKind::RichText { select, .. } = &mut self.kind {
            *select = Some(Arc::new(selectable));
            self.cursor = CursorKind::Text;
        }
        self
    }

    pub fn icon(icon: IconKind, color: Color, size: f32) -> Self {
        let mut el = Self::container(Role::Region);
        el.style.flex_shrink = 0.0;
        el.kind = ElementKind::Icon {
            icon,
            color,
            size,
            rotation: 0.0,
        };
        el
    }

    pub fn with_rotation(mut self, rotation: f32) -> Self {
        if let ElementKind::Icon {
            rotation: current, ..
        } = &mut self.kind
        {
            *current = rotation;
        }
        self
    }

    pub fn pixel_art(sprite: PixelSpriteKind, size: f32) -> Self {
        let mut el = Self::container(Role::Region);
        el.style.flex_shrink = 0.0;
        el.kind = ElementKind::PixelArt { sprite, size };
        el
    }

    pub fn radial_glow(
        center_x_frac: f32,
        center_y_frac: f32,
        radius_x: f32,
        radius_y: f32,
        color: Color,
    ) -> Self {
        let mut el = Self::container(Role::Region);
        el.kind = ElementKind::RadialGlow {
            center_x_frac,
            center_y_frac,
            radius_x,
            radius_y,
            color,
        };
        el
    }

    pub fn orbit25(time_sec: f32, active_workers: u32, dark_mode: bool, accent: Color) -> Self {
        Self::orbit25_with_scene(
            time_sec,
            active_workers,
            dark_mode,
            accent,
            OrbitSceneParams::default(),
        )
    }

    pub fn orbit25_with_scene(
        time_sec: f32,
        active_workers: u32,
        dark_mode: bool,
        accent: Color,
        scene: OrbitSceneParams,
    ) -> Self {
        let mut el = Self::container(Role::Canvas);
        el.kind = ElementKind::Orbit25 {
            time_sec,
            active_workers,
            dark_mode,
            accent,
            scene,
        };
        el
    }

    pub fn web(id: impl Into<String>, content: WebContent) -> Self {
        let id = id.into();
        let mut el = Self::container(Role::WebPage)
            .with_test_id(id.clone())
            .with_focusable(true)
            .with_action(UiAction::Native(NativeAction::EnterPage {
                surface_id: id.clone(),
            }));
        el.kind = ElementKind::Web { id, content };
        el
    }

    pub fn with_test_id(mut self, test_id: impl Into<String>) -> Self {
        self.test_id = Some(test_id.into());
        self
    }

    pub fn with_role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }

    pub fn with_style(mut self, style: LayoutStyle) -> Self {
        self.style = style;
        self
    }

    pub fn with_background(mut self, color: Color) -> Self {
        self.background = Some(color);
        self
    }

    pub fn with_border(mut self, border: Border) -> Self {
        self.border = Some(border);
        self
    }

    pub fn with_radii(mut self, radii: CornerRadii) -> Self {
        self.radii = radii;
        self
    }

    pub fn with_radius(mut self, radius: f32) -> Self {
        self.radii = CornerRadii::all(radius);
        self
    }

    pub fn with_shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    pub fn with_action(mut self, action: UiAction) -> Self {
        self.action = Some(action);
        if self.cursor == CursorKind::Default {
            self.cursor = CursorKind::Pointer;
        }
        self
    }

    pub fn with_focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }

    pub fn with_focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn with_checked(mut self, checked: Option<bool>) -> Self {
        self.checked = checked;
        self
    }

    pub fn with_cursor(mut self, cursor: CursorKind) -> Self {
        self.cursor = cursor;
        self
    }

    pub fn with_normal_tracking(mut self) -> Self {
        self.tracking = TextTracking::Normal;
        self
    }

    pub fn with_body_tracking(mut self) -> Self {
        self.tracking = TextTracking::Body;
        self
    }

    pub fn with_letter_spacing(mut self, px: f32) -> Self {
        match &mut self.kind {
            ElementKind::Text { style, .. } => {
                style.font = style.font.tracked(px);
            }
            ElementKind::Editor(spec) => {
                spec.style.font = spec.style.font.tracked(px);
            }
            ElementKind::RichText { text, .. } => {
                for span in &mut Arc::make_mut(text).spans {
                    span.font = span.font.tracked(px);
                }
            }
            _ => {}
        }
        self
    }

    pub fn with_letter_spacing_em(mut self, em: f32) -> Self {
        match &mut self.kind {
            ElementKind::Text { style, .. } => {
                style.font = style.font.tracked(style.size * em);
            }
            ElementKind::Editor(spec) => {
                spec.style.font = spec.style.font.tracked(spec.style.size * em);
            }
            ElementKind::RichText { text, .. } => {
                for span in &mut Arc::make_mut(text).spans {
                    span.font = span.font.tracked(span.size * em);
                }
            }
            _ => {}
        }
        self
    }

    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Element>) -> Self {
        self.children.extend(children);
        self
    }
}

enum LeafMeasure<'a> {
    Text { text: &'a str, style: &'a TextStyle },
    Rich(&'a RichText),
    Image(Size),
    Icon { size: f32 },
    PixelArt { size: f32 },
    Editor(&'a EditorSpec),
}

struct LayoutNode {
    taffy_id: taffy::NodeId,
    children: Vec<LayoutNode>,
}

fn dim_to_dimension(dim: Dim) -> taffy::Dimension {
    match dim {
        Dim::Auto => taffy::Dimension::AUTO,
        Dim::Px(px) => taffy::Dimension::length(px),
        Dim::Percent(pct) => taffy::Dimension::percent(pct / 100.0),
    }
}

fn dim_to_lpa(dim: Dim) -> taffy::LengthPercentageAuto {
    match dim {
        Dim::Auto => taffy::LengthPercentageAuto::AUTO,
        Dim::Px(px) => taffy::LengthPercentageAuto::length(px),
        Dim::Percent(pct) => taffy::LengthPercentageAuto::percent(pct / 100.0),
    }
}

fn edges_to_lp(edges: Edges) -> taffy::Rect<taffy::LengthPercentage> {
    taffy::Rect {
        top: taffy::LengthPercentage::length(edges.top),
        right: taffy::LengthPercentage::length(edges.right),
        bottom: taffy::LengthPercentage::length(edges.bottom),
        left: taffy::LengthPercentage::length(edges.left),
    }
}

fn edges_to_lpa(edges: Edges) -> taffy::Rect<taffy::LengthPercentageAuto> {
    taffy::Rect {
        top: taffy::LengthPercentageAuto::length(edges.top),
        right: taffy::LengthPercentageAuto::length(edges.right),
        bottom: taffy::LengthPercentageAuto::length(edges.bottom),
        left: taffy::LengthPercentageAuto::length(edges.left),
    }
}

fn opt_lpa(v: Option<f32>) -> taffy::LengthPercentageAuto {
    match v {
        Some(px) => taffy::LengthPercentageAuto::length(px),
        None => taffy::LengthPercentageAuto::AUTO,
    }
}

fn to_taffy_style(style: &LayoutStyle, border: Option<Border>) -> taffy::Style {
    let mut width = dim_to_dimension(style.width);
    let mut height = dim_to_dimension(style.height);
    let mut position = taffy::Position::Relative;
    let mut inset = taffy::Rect {
        top: taffy::LengthPercentageAuto::AUTO,
        right: taffy::LengthPercentageAuto::AUTO,
        bottom: taffy::LengthPercentageAuto::AUTO,
        left: taffy::LengthPercentageAuto::AUTO,
    };

    if let Some(ins) = style.inset {
        position = taffy::Position::Absolute;
        inset = taffy::Rect {
            left: opt_lpa(ins.left),
            right: opt_lpa(ins.right),
            top: opt_lpa(ins.top),
            bottom: opt_lpa(ins.bottom),
        };
    } else if let Some(rect) = style.absolute {
        position = taffy::Position::Absolute;
        inset.left = taffy::LengthPercentageAuto::length(rect.x);
        inset.top = taffy::LengthPercentageAuto::length(rect.y);
        if style.width == Dim::Auto && rect.width > 0.0 {
            width = taffy::Dimension::length(rect.width);
        }
        if style.height == Dim::Auto && rect.height > 0.0 {
            height = taffy::Dimension::length(rect.height);
        }
    }

    let overflow = if style.overflow_clip {
        taffy::Point {
            x: taffy::Overflow::Hidden,
            y: taffy::Overflow::Hidden,
        }
    } else {
        taffy::Point {
            x: taffy::Overflow::Visible,
            y: taffy::Overflow::Visible,
        }
    };

    let taffy_border = match border {
        Some(b) if b.width > 0.0 => taffy::Rect {
            top: taffy::LengthPercentage::length(b.width),
            right: taffy::LengthPercentage::length(b.width),
            bottom: taffy::LengthPercentage::length(b.width),
            left: taffy::LengthPercentage::length(b.width),
        },
        _ => taffy::Rect {
            top: taffy::LengthPercentage::length(0.0),
            right: taffy::LengthPercentage::length(0.0),
            bottom: taffy::LengthPercentage::length(0.0),
            left: taffy::LengthPercentage::length(0.0),
        },
    };

    let (display, grid_template_columns) = match style.grid_columns {
        0 => (taffy::Display::Flex, Vec::new()),
        n => (
            taffy::Display::Grid,
            vec![taffy::GridTemplateComponent::AUTO; usize::from(n)],
        ),
    };

    taffy::Style {
        display,
        grid_template_columns,
        position,
        inset,
        overflow,
        flex_direction: match style.direction {
            Direction::Row => taffy::FlexDirection::Row,
            Direction::Column => taffy::FlexDirection::Column,
        },
        size: taffy::Size { width, height },
        min_size: taffy::Size {
            width: dim_to_lpa(style.min_width),
            height: dim_to_lpa(style.min_height),
        },
        max_size: taffy::Size {
            width: dim_to_lpa(style.max_width),
            height: dim_to_lpa(style.max_height),
        },
        flex_grow: style.flex_grow,
        flex_shrink: style.flex_shrink,
        gap: taffy::Size {
            width: taffy::LengthPercentage::length(style.gap),
            height: taffy::LengthPercentage::length(style.gap),
        },
        padding: edges_to_lp(style.padding),
        border: taffy_border,
        margin: edges_to_lpa(style.margin),
        align_items: Some(match style.align_items {
            Align::Start => taffy::AlignItems::FLEX_START,
            Align::Center => taffy::AlignItems::CENTER,
            Align::End => taffy::AlignItems::FLEX_END,
            Align::Stretch => taffy::AlignItems::STRETCH,
        }),
        justify_content: Some(match style.justify_content {
            // why: auto columns only share the spare width when the content is stretched.
            Justify::Start if style.grid_columns > 0 => taffy::JustifyContent::STRETCH,
            Justify::Start => taffy::JustifyContent::FLEX_START,
            Justify::Center => taffy::JustifyContent::CENTER,
            Justify::End => taffy::JustifyContent::FLEX_END,
            Justify::SpaceBetween => taffy::JustifyContent::SPACE_BETWEEN,
            Justify::SpaceAround => taffy::JustifyContent::SPACE_AROUND,
        }),
        ..taffy::Style::DEFAULT
    }
}

fn build_taffy_tree<'a>(
    tree: &mut taffy::TaffyTree<LeafMeasure<'a>>,
    element: &'a Element,
    in_scroll: bool,
) -> LayoutNode {
    let mut taffy_style = to_taffy_style(&element.style, element.border);
    if in_scroll {
        // why: content must overflow a scroll container, not shrink to fit it.
        taffy_style.flex_shrink = 0.0;
    }
    let scrolls = element
        .interact
        .as_ref()
        .is_some_and(|i| i.scroll.is_some());

    if element.children.is_empty() {
        let taffy_id = match &element.kind {
            ElementKind::Text { text, style } => tree
                .new_leaf_with_context(
                    taffy_style,
                    LeafMeasure::Text {
                        text: text.as_str(),
                        style,
                    },
                )
                .expect("taffy leaf allocation"),
            ElementKind::RichText { text, .. } => tree
                .new_leaf_with_context(taffy_style, LeafMeasure::Rich(text))
                .expect("taffy leaf allocation"),
            ElementKind::Image { natural, .. } => tree
                .new_leaf_with_context(taffy_style, LeafMeasure::Image(*natural))
                .expect("taffy leaf allocation"),
            ElementKind::Icon { size, .. } => tree
                .new_leaf_with_context(taffy_style, LeafMeasure::Icon { size: *size })
                .expect("taffy leaf allocation"),
            ElementKind::PixelArt { size, .. } => tree
                .new_leaf_with_context(taffy_style, LeafMeasure::PixelArt { size: *size })
                .expect("taffy leaf allocation"),
            ElementKind::Editor(spec) => tree
                .new_leaf_with_context(taffy_style, LeafMeasure::Editor(spec))
                .expect("taffy leaf allocation"),
            ElementKind::Box
            | ElementKind::Drawing { .. }
            | ElementKind::Orbit25 { .. }
            | ElementKind::RadialGlow { .. }
            | ElementKind::Web { .. } => tree.new_leaf(taffy_style).expect("taffy leaf allocation"),
        };
        LayoutNode {
            taffy_id,
            children: Vec::new(),
        }
    } else {
        let mut child_nodes = Vec::with_capacity(element.children.len());
        let mut child_ids = Vec::with_capacity(element.children.len());
        for child in &element.children {
            let built = if is_layer(child) {
                LayoutNode {
                    taffy_id: tree
                        .new_leaf(taffy::Style {
                            display: taffy::Display::None,
                            ..taffy::Style::DEFAULT
                        })
                        .expect("taffy leaf allocation"),
                    children: Vec::new(),
                }
            } else {
                build_taffy_tree(tree, child, scrolls)
            };
            child_ids.push(built.taffy_id);
            child_nodes.push(built);
        }
        let taffy_id = tree
            .new_with_children(taffy_style, &child_ids)
            .expect("taffy branch allocation");
        LayoutNode {
            taffy_id,
            children: child_nodes,
        }
    }
}

fn is_layer(element: &Element) -> bool {
    element
        .interact
        .as_ref()
        .is_some_and(|i| i.layer.is_some())
}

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
}

#[allow(clippy::too_many_arguments)]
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
                let shown = if element.style.ellipsis {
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
            let shown = if element.style.ellipsis {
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
            follow: spec.follow.clone(),
            follow_smooth: spec.follow_smooth,
            natural_height,
            measure_height: spec.measure_height,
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
    if let ElementKind::Web { id, content } = &element.kind {
        ctx.web_surfaces.push((
            ctx.paint_list.commands.len(),
            WebSurface {
                id: id.clone(),
                content: content.clone(),
                bounds: to_screen.apply_rect(content_bounds),
                clip: child_clip,
                occluders: Vec::new(),
                corner_radius: element.radii.tl,
            },
        ));
    }

    if element.style.overflow_clip {
        ctx.paint_list.push(PaintCommand::PopClip);
    }
    if let Some(effects) = effects.filter(|e| e.opacity < 1.0) {
        let opacity = effects.opacity.max(0.0);
        if opacity <= 0.0 {
            ctx.paint_list.commands.truncate(first_command);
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
                    fade(command, opacity);
                }
            } else if draws > 0 {
                ctx.paint_list
                    .commands
                    .insert(first_command, PaintCommand::PushOpacity(opacity));
                ctx.paint_list.push(PaintCommand::PopOpacity);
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
    if text.spans.iter().all(|s| s.action.is_none() && s.hover.is_none()) {
        return;
    }
    let layout = ctx.measurer.layout_rich(text, Some(bounds.width));
    for (idx, span) in text.spans.iter().enumerate() {
        if span.action.is_none() && span.hover.is_none() {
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

const THUMB_WIDTH: f32 = 6.0;
const THUMB_MIN: f32 = 24.0;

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

fn fade(command: &mut PaintCommand, opacity: f32) {
    match command {
        PaintCommand::Rect {
            fill,
            border,
            shadow,
            ..
        } => {
            fill.a *= opacity;
            if let Some(border) = border {
                border.color.a *= opacity;
            }
            if let Some(shadow) = shadow {
                shadow.color.a *= opacity;
            }
        }
        PaintCommand::Text { style, .. } => style.color.a *= opacity,
        PaintCommand::Icon { color, .. } | PaintCommand::RadialGlow { color, .. } => {
            color.a *= opacity;
        }
        _ => {}
    }
}

fn layout_tree<'a>(
    root: &'a Element,
    available: Size,
    size: Option<Size>,
    max_height: Option<f32>,
    measurer: &dyn TextMeasurer,
) -> (taffy::TaffyTree<LeafMeasure<'a>>, LayoutNode) {
    let mut tree: taffy::TaffyTree<LeafMeasure<'a>> = taffy::TaffyTree::new();
    tree.disable_rounding();
    let root_node = build_taffy_tree(&mut tree, root, false);
    if size.is_some() || max_height.is_some() {
        let mut style = tree
            .style(root_node.taffy_id)
            .expect("style exists for built node")
            .clone();
        if let Some(size) = size {
            style.size = taffy::Size {
                width: taffy::Dimension::length(size.width),
                height: taffy::Dimension::length(size.height),
            };
        }
        if let Some(max) = max_height {
            style.max_size.height = taffy::LengthPercentageAuto::length(max);
        }
        tree.set_style(root_node.taffy_id, style)
            .expect("style exists for built node");
    }

    let available_space = taffy::Size {
        width: taffy::AvailableSpace::Definite(available.width),
        height: taffy::AvailableSpace::Definite(available.height),
    };
    tree.compute_layout_with_measure(
        root_node.taffy_id,
        available_space,
        |inputs, _node_id, node_context, style| {
            taffy::compute_leaf_layout(
                inputs,
                style,
                |_, _| 0.0,
                |known_dimensions, available| match node_context {
                    Some(LeafMeasure::Text { text, style }) => {
                        let max_width = known_dimensions.width.or_else(|| match available.width {
                            taffy::AvailableSpace::Definite(w) => Some(w.max(0.0)),
                            taffy::AvailableSpace::MinContent => Some(0.0),
                            taffy::AvailableSpace::MaxContent => None,
                        });
                        let metrics = measurer.measure(text, style, max_width);
                        taffy::Size {
                            width: metrics.width,
                            height: metrics.height,
                        }
                    }
                    Some(LeafMeasure::Rich(text)) => {
                        let max_width = known_dimensions.width.or(match available.width {
                            taffy::AvailableSpace::Definite(w) => Some(w.max(0.0)),
                            taffy::AvailableSpace::MinContent => Some(0.0),
                            taffy::AvailableSpace::MaxContent => None,
                        });
                        let layout = measurer.layout_rich(text, max_width);
                        taffy::Size {
                            width: layout.width,
                            height: layout.height,
                        }
                    }
                    Some(LeafMeasure::Image(natural)) => {
                        let aspect = natural.width / natural.height.max(1.0);
                        let room = match available.width {
                            taffy::AvailableSpace::Definite(w) => w.max(0.0),
                            taffy::AvailableSpace::MinContent => 0.0,
                            taffy::AvailableSpace::MaxContent => f32::INFINITY,
                        };
                        match (known_dimensions.width, known_dimensions.height) {
                            (Some(width), Some(height)) => taffy::Size { width, height },
                            (None, Some(height)) => taffy::Size {
                                width: height * aspect,
                                height,
                            },
                            (width, None) => {
                                let width = width.unwrap_or(natural.width.min(room));
                                taffy::Size {
                                    width,
                                    height: width / aspect.max(f32::EPSILON),
                                }
                            }
                        }
                    }
                    Some(LeafMeasure::Editor(spec)) => {
                        let width = known_dimensions.width.unwrap_or(match available.width {
                            taffy::AvailableSpace::Definite(w) => w.max(0.0),
                            taffy::AvailableSpace::MinContent => 0.0,
                            taffy::AvailableSpace::MaxContent => 160.0,
                        });
                        let size = editor::measure(spec, width, measurer);
                        taffy::Size {
                            width: size.width,
                            height: size.height,
                        }
                    }
                    Some(LeafMeasure::Icon { size } | LeafMeasure::PixelArt { size }) => {
                        taffy::Size {
                            width: *size,
                            height: *size,
                        }
                    }
                    None => known_dimensions.unwrap_or(taffy::Size::ZERO),
                },
            )
        },
    )
    .expect("taffy layout computation");
    (tree, root_node)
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

pub fn cut_to_width(
    text: &str,
    style: &TextStyle,
    width: f32,
    measurer: &dyn TextMeasurer,
) -> String {
    let fits = |shown: &str| measurer.measure(shown, style, None).width <= width + 0.5;
    let line = text.lines().next().unwrap_or_default();
    if line.len() == text.len() && fits(line) {
        return text.to_string();
    }
    let ends: Vec<usize> = std::iter::once(0)
        .chain(line.grapheme_indices(true).map(|(at, g)| at + g.len()))
        .collect();
    let cut = |end: usize| format!("{}…", line[..end].trim_end());
    let kept = ends.partition_point(|&end| fits(&cut(end)));
    cut(ends[kept.saturating_sub(1)])
}

fn cut_rich_to_width(
    rich: &Arc<RichText>,
    width: f32,
    measurer: &dyn TextMeasurer,
) -> Arc<RichText> {
    let has_newline = rich.spans.iter().any(|s| s.text.contains('\n'));
    if !has_newline && measurer.layout_rich(rich, None).width <= width + 0.5 {
        return Arc::clone(rich);
    }
    let mut first_line: Vec<(usize, &str)> = Vec::new();
    for (idx, span) in rich.spans.iter().enumerate() {
        if let Some(nl) = span.text.find('\n') {
            if nl > 0 {
                first_line.push((idx, &span.text[..nl]));
            }
            break;
        }
        first_line.push((idx, span.text.as_str()));
    }
    let mut cuts: Vec<(usize, usize)> = vec![(0, 0)];
    for &(span_idx, slice) in &first_line {
        for (at, g) in slice.grapheme_indices(true) {
            cuts.push((span_idx, at + g.len()));
        }
    }
    let build = |limit: (usize, usize)| -> RichText {
        let mut spans = Vec::new();
        for &(span_idx, slice) in &first_line {
            if span_idx < limit.0 {
                let mut span = rich.spans[span_idx].clone();
                span.text = slice.to_string();
                spans.push(span);
            } else if span_idx == limit.0 {
                let prefix = &slice[..limit.1.min(slice.len())];
                if !prefix.is_empty() {
                    let mut span = rich.spans[span_idx].clone();
                    span.text = prefix.to_string();
                    spans.push(span);
                }
                break;
            }
        }
        while let Some(last) = spans.last_mut() {
            let trimmed = last.text.trim_end();
            if trimmed.is_empty() {
                spans.pop();
            } else {
                if trimmed.len() != last.text.len() {
                    last.text.truncate(trimmed.len());
                }
                break;
            }
        }
        if let Some(last) = spans.last_mut() {
            last.text.push('…');
        } else {
            let mut span = rich.spans.first().cloned().unwrap_or_else(|| {
                roger_core::TextSpan::new(
                    "…",
                    &TextStyle {
                        font: roger_core::FontKind::Sans,
                        size: rich.size,
                        weight: rich.weight,
                        line_height: rich.line_height,
                        color: Color::WHITE,
                        align: rich.align,
                        wrap: false,
                    },
                )
            });
            span.text = "…".into();
            spans.push(span);
        }
        RichText {
            spans,
            wrap: false,
            ..(**rich).clone()
        }
    };
    let kept = cuts.partition_point(|&limit| {
        let candidate = build(limit);
        measurer.layout_rich(&candidate, None).width <= width + 0.5
    });
    Arc::new(build(cuts[kept.saturating_sub(1)]))
}

pub fn apply_text_tracking(root: &mut Element) {
    apply_tracking_inner(root, false);
}

fn apply_tracking_inner(el: &mut Element, in_control: bool) {
    let inherited = if is_layer(el) { false } else { in_control };
    let next = match el.tracking {
        TextTracking::Normal => true,
        TextTracking::Body => false,
        TextTracking::Inherit => {
            inherited
                || matches!(
                    el.role,
                    Role::Button | Role::Tab | Role::Switch | Role::MenuItem | Role::TextBox
                )
        }
    };
    if next {
        match &mut el.kind {
            ElementKind::Text { style, .. } if !style.font.is_explicit_tracking() => {
                style.font = style.font.normal();
            }
            ElementKind::Editor(spec) if !spec.style.font.is_explicit_tracking() => {
                spec.style.font = spec.style.font.normal();
            }
            ElementKind::RichText { text, .. }
                if text.spans.iter().any(|s| !s.font.is_explicit_tracking()) =>
            {
                for s in &mut Arc::make_mut(text).spans {
                    if !s.font.is_explicit_tracking() {
                        s.font = s.font.normal();
                    }
                }
            }
            _ => {}
        }
    }
    for child in &mut el.children {
        apply_tracking_inner(child, next);
    }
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
    };

    let root_id = walk_and_emit(&tree, root, &root_node, 0.0, 0.0, None, Transform::IDENTITY, &mut ctx);
    // why: layers are laid out after everything else so they escape clipping, paint on top, and
    // can read the final position of their anchor.
    while let Some(deferred) = ctx.deferred.pop_front() {
        emit_layer(deferred, viewport, &mut ctx);
    }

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

    FrameOutput {
        paint_list: ctx.paint_list,
        ui_tree: UiTree {
            root: root_id,
            nodes: ctx.ui_nodes,
        },
        hit_regions: ctx.hit_regions,
        interaction: ctx.interaction,
        web_surfaces,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{ApproxTextMeasurer, FontKind};

    #[test]
    fn computes_row_and_column_flexbox_with_gap_padding_and_grow() {
        let root = Element::container(Role::Window)
            .with_test_id("root")
            .with_style(
                LayoutStyle::row()
                    .w(400.0)
                    .h(200.0)
                    .p(10.0)
                    .gap(20.0),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("sidebar")
                    .with_style(LayoutStyle::column().w(100.0).h_full()),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("main")
                    .with_style(LayoutStyle::column().grow(1.0).h_full().gap(10.0).p(8.0))
                    .child(
                        Element::container(Role::Region)
                            .with_test_id("header")
                            .with_style(LayoutStyle::row().h(40.0)),
                    )
                    .child(
                        Element::container(Role::Region)
                            .with_test_id("body")
                            .with_style(LayoutStyle::column().grow(1.0)),
                    ),
            );

        let frame = compute_frame(&root, Size::new(400.0, 200.0), &ApproxTextMeasurer);

        let sidebar = frame.ui_tree.find_by_test_id("sidebar").unwrap();
        assert_eq!(sidebar.bounds, Rect::new(10.0, 10.0, 100.0, 180.0));

        let main = frame.ui_tree.find_by_test_id("main").unwrap();
        assert_eq!(main.bounds, Rect::new(130.0, 10.0, 260.0, 180.0));

        let header = frame.ui_tree.find_by_test_id("header").unwrap();
        assert_eq!(header.bounds, Rect::new(138.0, 18.0, 244.0, 40.0));

        let body = frame.ui_tree.find_by_test_id("body").unwrap();
        assert_eq!(body.bounds, Rect::new(138.0, 68.0, 244.0, 114.0));
    }

    #[test]
    fn web_element_reports_its_clip_and_what_is_painted_over_it() {
        let page = || {
            Element::web(
                "page",
                WebContent::Html {
                    html: "<p>hi</p>".into(),
                },
            )
            .with_background(Color::BLACK)
            .with_style(LayoutStyle::column().w(200.0).h(300.0).shrink(0.0))
            .child(
                Element::container(Role::Region)
                    .with_background(Color::WHITE)
                    .with_style(LayoutStyle::column().w(50.0).h(50.0)),
            )
        };
        let scroller = Element::container(Role::Region)
            .with_style(LayoutStyle::column().w(200.0).h(100.0).clip())
            .child(page());
        let popover = Element::container(Role::Dialog)
            .with_background(Color::WHITE)
            .with_style(LayoutStyle::column().absolute(Rect::new(150.0, 20.0, 100.0, 30.0)));
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(400.0).h(400.0))
            .child(scroller)
            .child(popover);

        let frame = compute_frame(&root, Size::new(400.0, 400.0), &ApproxTextMeasurer);

        let [surface] = frame.web_surfaces.as_slice() else {
            panic!("expected one web surface, got {:?}", frame.web_surfaces);
        };
        assert_eq!(surface.bounds, Rect::new(0.0, 0.0, 200.0, 300.0));
        assert_eq!(surface.clip, Some(Rect::new(0.0, 0.0, 200.0, 100.0)));
        assert_eq!(surface.occluders, vec![Rect::new(150.0, 20.0, 50.0, 30.0)]);
    }

    #[test]
    fn measures_wrapped_text_intrinsically_with_approx_measurer() {
        let style = TextStyle {
            font: FontKind::Sans,
            size: 14.0,
            line_height: 1.5,
            wrap: true,
            ..TextStyle::default()
        };
        let long_text = "The quick brown fox jumps over the lazy dog inside a narrow column";
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(140.0).p(10.0))
            .child(
                Element::text(long_text, style.clone())
                    .with_test_id("paragraph"),
            );

        let frame = compute_frame(&root, Size::new(140.0, 400.0), &ApproxTextMeasurer);
        let para = frame.ui_tree.find_by_test_id("paragraph").unwrap();
        let expected = ApproxTextMeasurer.measure(long_text, &style, Some(120.0));

        assert!(expected.line_count > 1);
        assert_eq!(para.bounds.width, 120.0);
        assert!((para.bounds.height - expected.height).abs() < 1.0);

        let text_cmd = frame
            .paint_list
            .commands
            .iter()
            .find_map(|cmd| match cmd {
                PaintCommand::Text { bounds, text, .. } => Some((*bounds, text.as_str())),
                _ => None,
            })
            .expect("emits Text paint command");
        assert_eq!(text_cmd.0, para.bounds);
        assert_eq!(text_cmd.1, long_text);
    }

    #[test]
    fn emits_push_pop_clip_and_clips_hit_regions() {
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(300.0).h(300.0))
            .child(
                Element::container(Role::List)
                    .with_test_id("viewport")
                    .with_style(LayoutStyle::column().w(200.0).h(100.0).clip())
                    .with_background(Color::BLACK)
                    .child(
                        Element::container(Role::Button)
                            .with_test_id("visible-btn")
                            .with_label("Visible")
                            .with_style(LayoutStyle::row().h(40.0).shrink(0.0))
                            .with_action(UiAction::Custom("visible".into())),
                    )
                    .child(
                        Element::container(Role::Button)
                            .with_test_id("partial-btn")
                            .with_label("Partial")
                            .with_style(LayoutStyle::row().h(80.0).shrink(0.0))
                            .with_action(UiAction::Custom("partial".into())),
                    )
                    .child(
                        Element::container(Role::Button)
                            .with_test_id("offscreen-btn")
                            .with_label("Offscreen")
                            .with_style(LayoutStyle::row().h(40.0).shrink(0.0))
                            .with_action(UiAction::Custom("offscreen".into())),
                    ),
            );

        let frame = compute_frame(&root, Size::new(300.0, 300.0), &ApproxTextMeasurer);

        let push_pos = frame
            .paint_list
            .commands
            .iter()
            .position(|c| matches!(c, PaintCommand::PushClip { bounds } if *bounds == Rect::new(0.0, 0.0, 200.0, 100.0)));
        let pop_pos = frame
            .paint_list
            .commands
            .iter()
            .position(|c| matches!(c, PaintCommand::PopClip));
        assert!(push_pos.is_some());
        assert!(pop_pos.is_some());
        assert!(push_pos.unwrap() < pop_pos.unwrap());

        let visible_hit = frame.hit_test(Point::new(50.0, 20.0)).unwrap();
        assert_eq!(visible_hit.test_id.as_deref(), Some("visible-btn"));
        assert_eq!(visible_hit.action, Some(UiAction::Custom("visible".into())));
        assert_eq!(visible_hit.cursor, CursorKind::Pointer);

        let partial_inside = frame.hit_test(Point::new(50.0, 90.0)).unwrap();
        assert_eq!(partial_inside.test_id.as_deref(), Some("partial-btn"));
        assert_eq!(partial_inside.bounds, Rect::new(0.0, 40.0, 200.0, 60.0));

        assert!(frame.hit_test(Point::new(50.0, 110.0)).is_none());
        assert!(frame.hit_test(Point::new(50.0, 130.0)).is_none());
        assert!(frame.action_for_test_id("offscreen-btn").is_none());
    }

    #[test]
    fn formats_indented_ui_tree_hierarchy() {
        let root = Element::container(Role::Window)
            .with_test_id("app-root")
            .with_label("Roger")
            .with_style(LayoutStyle::column().w_full().h_full())
            .child(
                Element::container(Role::TabList)
                    .with_label("Filters")
                    .with_style(LayoutStyle::row().gap(4.0))
                    .child(
                        Element::container(Role::Tab)
                            .with_test_id("tab-all")
                            .with_label("All")
                            .with_selected(true),
                    )
                    .child(
                        Element::container(Role::Button)
                            .with_test_id("send-btn")
                            .with_label("Send")
                            .with_focused(true)
                            .with_focusable(true),
                    ),
            );

        let frame = compute_frame(&root, Size::new(800.0, 600.0), &ApproxTextMeasurer);
        let formatted = frame.ui_tree.format_indented();

        assert_eq!(
            formatted,
            concat!(
                "- window \"Roger\" [id=app-root]\n",
                "  - tablist \"Filters\"\n",
                "    - tab \"All\" [id=tab-all] [selected]\n",
                "    - button \"Send\" [id=send-btn] [focused]\n",
            )
        );
    }

    #[test]
    fn measures_icons_as_squares_and_emits_orbit25_and_absolute_nodes() {
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::row().w(300.0).h(200.0).align(Align::Start))
            .child(
                Element::icon(IconKind::Sparkle, Color::WHITE, 18.0).with_test_id("sparkle-icon"),
            )
            .child(
                Element::orbit25(1.5, 4, true, Color::WHITE)
                    .with_test_id("orbit")
                    .with_style(LayoutStyle::default().w(64.0).h(64.0)),
            )
            .child(
                Element::container(Role::Dialog)
                    .with_test_id("overlay")
                    .with_style(LayoutStyle::default().absolute(Rect::new(40.0, 50.0, 120.0, 80.0)))
                    .with_background(Color::BLACK),
            );

        let frame = compute_frame(&root, Size::new(300.0, 200.0), &ApproxTextMeasurer);

        let icon = frame.ui_tree.find_by_test_id("sparkle-icon").unwrap();
        assert_eq!(icon.bounds, Rect::new(0.0, 0.0, 18.0, 18.0));

        let orbit = frame.ui_tree.find_by_test_id("orbit").unwrap();
        assert_eq!(orbit.bounds, Rect::new(18.0, 0.0, 64.0, 64.0));

        let overlay = frame.ui_tree.find_by_test_id("overlay").unwrap();
        assert_eq!(overlay.bounds, Rect::new(40.0, 50.0, 120.0, 80.0));

        assert!(frame
            .paint_list
            .commands
            .iter()
            .any(|c| matches!(c, PaintCommand::Icon { icon: IconKind::Sparkle, bounds, .. } if *bounds == Rect::new(0.0, 0.0, 18.0, 18.0))));
        assert!(frame
            .paint_list
            .commands
            .iter()
            .any(|c| matches!(c, PaintCommand::Orbit25 { active_workers: 4, dark_mode: true, bounds, .. } if *bounds == Rect::new(18.0, 0.0, 64.0, 64.0))));
    }

    #[test]
    fn an_overlay_with_an_anchor_is_placed_against_it() {
        let mut layer = LayerSpec::overlay();
        layer.anchor = Some(Anchor::Node("field".into()));
        layer.placement = Placement {
            side: Side::Top,
            align: Align::Center,
            offset: 10.0,
        };
        let root = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w(400.0).h(300.0).justify(Justify::End))
            .child(
                Element::container(Role::Region)
                    .with_test_id("field")
                    .with_style(LayoutStyle::default().h(40.0)),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("notice")
                    .with_style(LayoutStyle::default().w(100.0).h(30.0))
                    .with_layer(layer),
            );
        let frame = compute_frame(&root, Size::new(400.0, 300.0), &ApproxTextMeasurer);
        let notice = frame.ui_tree.find_by_test_id("notice").expect("notice");
        assert_eq!(notice.bounds, Rect::new(150.0, 220.0, 100.0, 30.0));
    }

    #[test]
    fn positions_absolute_inset_anchors_and_bars() {
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(800.0).h(600.0))
            .child(
                Element::container(Role::Region)
                    .with_test_id("threads-dock")
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::br(16.0, 16.0))
                            .w(220.0)
                            .h(48.0),
                    ),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("orch-bottom-left")
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::bl(16.0, 16.0))
                            .w(140.0)
                            .h(32.0),
                    ),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("auto-br")
                    .with_style(LayoutStyle::row().pos_absolute(AbsoluteInset::br(16.0, 16.0)))
                    .child(Element::icon(IconKind::Sparkle, Color::WHITE, 24.0)),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("top-left")
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::tl(12.0, 24.0))
                            .w(100.0)
                            .h(28.0),
                    ),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("top-right")
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::tr(12.0, 16.0))
                            .w(120.0)
                            .h(28.0),
                    ),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("launcher-dock")
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::bottom_bar(0.0))
                            .h(64.0),
                    ),
            )
            .child(
                Element::container(Role::Dialog)
                    .with_test_id("deck-overlay")
                    .with_style(LayoutStyle::column().pos_absolute(AbsoluteInset::fill())),
            )
            .child(
                Element::container(Role::Region)
                    .with_test_id("net-toolbar")
                    .with_style(
                        LayoutStyle::row()
                            .pos_absolute(AbsoluteInset::new(
                                Some(12.0),
                                Some(16.0),
                                None,
                                Some(104.0),
                            ))
                            .h(36.0),
                    ),
            );

        let frame = compute_frame(&root, Size::new(800.0, 600.0), &ApproxTextMeasurer);

        let threads_dock = frame.ui_tree.find_by_test_id("threads-dock").unwrap();
        assert_eq!(threads_dock.bounds, Rect::new(564.0, 536.0, 220.0, 48.0));

        let bottom_left = frame.ui_tree.find_by_test_id("orch-bottom-left").unwrap();
        assert_eq!(bottom_left.bounds, Rect::new(16.0, 552.0, 140.0, 32.0));

        let auto_br = frame.ui_tree.find_by_test_id("auto-br").unwrap();
        assert_eq!(auto_br.bounds, Rect::new(760.0, 560.0, 24.0, 24.0));

        let top_left = frame.ui_tree.find_by_test_id("top-left").unwrap();
        assert_eq!(top_left.bounds, Rect::new(24.0, 12.0, 100.0, 28.0));

        let top_right = frame.ui_tree.find_by_test_id("top-right").unwrap();
        assert_eq!(top_right.bounds, Rect::new(664.0, 12.0, 120.0, 28.0));

        let launcher = frame.ui_tree.find_by_test_id("launcher-dock").unwrap();
        assert_eq!(launcher.bounds, Rect::new(0.0, 536.0, 800.0, 64.0));

        let overlay = frame.ui_tree.find_by_test_id("deck-overlay").unwrap();
        assert_eq!(overlay.bounds, Rect::new(0.0, 0.0, 800.0, 600.0));

        let toolbar = frame.ui_tree.find_by_test_id("net-toolbar").unwrap();
        assert_eq!(toolbar.bounds, Rect::new(104.0, 12.0, 680.0, 36.0));
    }

    #[test]
    fn emits_pixel_art_and_radial_glow_paint_commands() {
        let glow_color = Color::rgba(0.37, 0.42, 0.82, 0.25);
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::row().w(400.0).h(300.0).align(Align::Start))
            .child(
                Element::radial_glow(0.5, 0.25, 220.0, 140.0, glow_color)
                    .with_test_id("ambient-glow")
                    .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
            )
            .child(
                Element::pixel_art(PixelSpriteKind::RogerAppIcon, 32.0)
                    .with_test_id("roger-app-icon"),
            )
            .child(
                Element::pixel_art(PixelSpriteKind::CrewBot(2), 20.0).with_test_id("crew-bot-icon"),
            );

        let frame = compute_frame(&root, Size::new(400.0, 300.0), &ApproxTextMeasurer);

        let glow = frame.ui_tree.find_by_test_id("ambient-glow").unwrap();
        assert_eq!(glow.bounds, Rect::new(0.0, 0.0, 400.0, 300.0));

        let app_icon = frame.ui_tree.find_by_test_id("roger-app-icon").unwrap();
        assert_eq!(app_icon.bounds, Rect::new(0.0, 0.0, 32.0, 32.0));

        let bot_icon = frame.ui_tree.find_by_test_id("crew-bot-icon").unwrap();
        assert_eq!(bot_icon.bounds, Rect::new(32.0, 0.0, 20.0, 20.0));

        assert!(frame.paint_list.commands.iter().any(|c| {
            matches!(
                c,
                PaintCommand::RadialGlow {
                    bounds,
                    center,
                    radius_x,
                    radius_y,
                    color,
                } if *bounds == Rect::new(0.0, 0.0, 400.0, 300.0)
                    && *center == Point::new(200.0, 75.0)
                    && (*radius_x - 220.0).abs() < f32::EPSILON
                    && (*radius_y - 140.0).abs() < f32::EPSILON
                    && *color == glow_color
            )
        }));

        assert!(frame.paint_list.commands.iter().any(|c| {
            matches!(
                c,
                PaintCommand::PixelArt {
                    bounds,
                    sprite: PixelSpriteKind::RogerAppIcon,
                } if *bounds == Rect::new(0.0, 0.0, 32.0, 32.0)
            )
        }));

        assert!(frame.paint_list.commands.iter().any(|c| {
            matches!(
                c,
                PaintCommand::PixelArt {
                    bounds,
                    sprite: PixelSpriteKind::CrewBot(2),
                } if *bounds == Rect::new(32.0, 0.0, 20.0, 20.0)
            )
        }));
    }

    #[test]
    fn transform_moves_hit_regions_with_the_painted_children() {
        let node = Element::container(Role::Button)
            .with_test_id("node")
            .with_style(LayoutStyle::default().absolute(Rect::new(20.0, 10.0, 40.0, 20.0)));
        let canvas = Element::container(Role::Canvas)
            .with_style(LayoutStyle::default().absolute(Rect::new(100.0, 50.0, 200.0, 100.0)).clip())
            .with_transform(Transform::new(5.0, 6.0, 2.0))
            .child(node);
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(400.0).h(300.0))
            .child(canvas);
        let frame = compute_frame(&root, Size::new(400.0, 300.0), &ApproxTextMeasurer);
        let hit = frame.hit_regions.iter().find(|h| h.test_id.as_deref() == Some("node")).unwrap();
        assert_eq!(hit.bounds, Rect::new(145.0, 76.0, 80.0, 40.0));
        assert!(frame.paint_list.commands.contains(&PaintCommand::PushTransform(
            Transform::new(105.0, 56.0, 2.0)
        )));
    }

    #[test]
    fn images_shrink_to_fit_and_keep_their_shape() {
        let image = Element::image("k", Size::new(400.0, 200.0), ObjectFit::Contain);
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(100.0).h(300.0).align(Align::Start))
            .child(image);
        let frame = compute_frame(&root, Size::new(100.0, 300.0), &ApproxTextMeasurer);
        let bounds = frame.paint_list.commands.iter().find_map(|c| match c {
            PaintCommand::Image { bounds, .. } => Some(*bounds),
            _ => None,
        });
        assert_eq!(bounds, Some(Rect::new(0.0, 0.0, 100.0, 50.0)));
    }

    #[test]
    fn fractional_text_heights_accumulate_without_per_row_drift() {
        let style = TextStyle {
            size: 9.5,
            line_height: 1.25,
            wrap: false,
            ..TextStyle::default()
        };
        let mut list = Element::column(Role::List)
            .with_test_id("list")
            .with_style(LayoutStyle::column().w(200.0));
        for i in 0..12 {
            list = list.child(
                Element::text(format!("row {i}"), style.clone()).with_test_id(format!("row-{i}")),
            );
        }
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(200.0).h(300.0).align(Align::Start))
            .child(list);
        let frame = compute_frame(&root, Size::new(200.0, 300.0), &ApproxTextMeasurer);
        let list_bounds = frame.ui_tree.find_by_test_id("list").unwrap().bounds;
        assert!((list_bounds.height - 142.5).abs() < 0.01, "got {}", list_bounds.height);
        let last_bounds = frame.ui_tree.find_by_test_id("row-11").unwrap().bounds;
        assert!((last_bounds.y - 130.625).abs() < 0.01, "got {}", last_bounds.y);
    }

    #[test]
    fn clipped_icons_are_omitted_from_paint_list() {
        let offscreen = Element::icon(roger_core::IconKind::Loader2, Color::WHITE, 12.0)
            .with_style(LayoutStyle::default().absolute(Rect::new(0.0, 200.0, 12.0, 12.0)));
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(100.0).h(100.0).clip())
            .child(offscreen);
        let frame = compute_frame(&root, Size::new(100.0, 100.0), &ApproxTextMeasurer);
        assert!(!frame
            .paint_list
            .commands
            .iter()
            .any(|c| matches!(c, PaintCommand::Icon { .. })));
    }

    #[test]
    fn grid_columns_align_across_rows_and_fill_the_width() {
        let style = TextStyle::default();
        let mut grid = Element::container(Role::Region).with_style(LayoutStyle::grid(2).w(400.0));
        for (i, text) in ["a", "b", "a much longer cell", "c"].into_iter().enumerate() {
            grid = grid.child(Element::text(text, style.clone()).with_test_id(format!("c{i}")));
        }
        let frame = compute_frame(&grid, Size::new(400.0, 200.0), &ApproxTextMeasurer);
        let cell = |i: usize| frame.ui_tree.find_by_test_id(&format!("c{i}")).unwrap().bounds;
        assert_eq!(cell(1).x, cell(3).x);
        assert!(cell(2).y > cell(0).y);
        assert!(cell(0).width > cell(1).width);
        assert!((cell(3).x + cell(3).width - 400.0).abs() < 0.5);
    }

    #[test]
    fn icon_rotation_is_preserved_in_paint_command() {
        let icon = Element::icon(roger_core::IconKind::ChevronDown, Color::WHITE, 10.0)
            .with_rotation(-std::f32::consts::FRAC_PI_2);
        let root = Element::container(Role::Window)
            .with_style(LayoutStyle::column().w(100.0).h(100.0))
            .child(icon);
        let frame = compute_frame(&root, Size::new(100.0, 100.0), &ApproxTextMeasurer);
        let angle = frame.paint_list.commands.iter().find_map(|c| match c {
            PaintCommand::Icon {
                icon: roger_core::IconKind::ChevronDown,
                rotation,
                ..
            } => Some(*rotation),
            _ => None,
        });
        assert_eq!(angle, Some(-std::f32::consts::FRAC_PI_2));
    }

    #[test]
    fn rich_text_ellipsis_truncates_and_preserves_leading_span_style() {
        let style = TextStyle {
            size: 11.0,
            wrap: false,
            ..TextStyle::default()
        };
        let mut key_span = roger_core::TextSpan::new("ENG-101", &style);
        key_span.color = Color::rgb(0.5, 0.6, 1.0);
        let rest_span = roger_core::TextSpan::new(
            ": Unify multi-currency VAT rounding across receipt printer",
            &style,
        );
        let mut el = Element::rich_text(RichText::new(&style, vec![key_span, rest_span])).ellipsis();
        el.style.max_width = Dim::Px(140.0);
        let root = Element::row(Role::Window)
            .with_style(LayoutStyle::row().w(400.0).h(40.0))
            .child(el);
        let frame = compute_frame(&root, Size::new(400.0, 40.0), &ApproxTextMeasurer);
        let painted = frame
            .paint_list
            .commands
            .iter()
            .find_map(|c| match c {
                PaintCommand::RichText { text, .. } => Some(text),
                _ => None,
            })
            .expect("painted rich text");
        assert_eq!(painted.spans[0].text, "ENG-101");
        assert_eq!(painted.spans[0].color, Color::rgb(0.5, 0.6, 1.0));
        let plain = painted.plain_text();
        assert!(plain.ends_with('…'), "expected ellipsis, got {plain:?}");
        assert!(plain.len() < 40, "expected truncated text, got {plain:?}");
    }

    #[test]
    fn apply_text_tracking_sets_normal_inside_controls_and_preserves_explicit() {
        let style = TextStyle::default();
        let mut root = Element::column(Role::Window)
            .child(Element::text("plain", style.clone()))
            .child(
                Element::row(Role::Button)
                    .child(Element::text("btn", style.clone()))
                    .child(Element::text("tracked", style.clone()).with_letter_spacing_em(0.02)),
            )
            .child(
                Element::row(Role::ListItem)
                    .with_normal_tracking()
                    .child(Element::text("row-btn", style.clone())),
            )
            .child(
                Element::row(Role::MenuItem)
                    .with_body_tracking()
                    .child(Element::text("div-hit", style.clone())),
            );
        apply_text_tracking(&mut root);
        let font_of = |el: &Element| match &el.kind {
            ElementKind::Text { style, .. } => style.font,
            _ => unreachable!(),
        };
        assert_eq!(font_of(&root.children[0]), FontKind::Sans);
        assert_eq!(font_of(&root.children[1].children[0]), FontKind::Sans.normal());
        assert_eq!(
            font_of(&root.children[1].children[1]),
            FontKind::Sans.tracked(13.0 * 0.02)
        );
        assert_eq!(font_of(&root.children[2].children[0]), FontKind::Sans.normal());
        assert_eq!(font_of(&root.children[3].children[0]), FontKind::Sans);
    }
}
