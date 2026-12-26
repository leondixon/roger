use roger_core::{
    occluders_after, Border, Color, CornerRadii, CursorKind, Edges, FrameOutput, HitRegion,
    IconKind, NodeId, ObjectFit, OrbitSceneParams, PaintCommand, PaintList, PixelSpriteKind, Point,
    Rect, RichText, Role, Selectable, SemanticNode, Shadow, Size, TextMeasurer, TextStyle,
    Transform, UiAction, UiTree, WebContent, WebSurface,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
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
    /// Lays children out in this many content-sized columns, row by row; 0 keeps flex layout.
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

    /// Children fill rows of `columns` cells. Columns fit their content and share spare width.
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
    /// Children are drawn beneath the page, so they serve as its loading or fallback content.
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
    /// Paint commands in the element's own coordinates.
    Drawing {
        commands: Arc<Vec<PaintCommand>>,
    },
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
    /// Pan and zoom applied to the children. Combine with `LayoutStyle::clip`.
    #[serde(default)]
    pub transform: Option<Transform>,
    pub kind: ElementKind,
    pub children: Vec<Element>,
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
            kind: ElementKind::Box,
            children: Vec::new(),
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

    /// Styled inline text. Spans with an action become hit regions of their own.
    pub fn rich_text(text: RichText) -> Self {
        let mut el = Self::container(Role::Text);
        el.label = text.plain_text();
        el.kind = ElementKind::RichText {
            text: Arc::new(text),
            select: None,
        };
        el
    }

    /// An image `natural` units large that shrinks to the space available, keeping its shape.
    pub fn image(source: impl Into<String>, natural: Size, fit: ObjectFit) -> Self {
        let mut el = Self::container(Role::Canvas);
        el.kind = ElementKind::Image {
            source: source.into(),
            natural,
            fit,
        };
        el
    }

    /// Paint commands with their origin at the element's top left corner. Give it a size:
    /// commands do not take part in layout.
    ///
    /// ```
    /// use roger_core::{Color, PaintCommand, Point, Stroke, Transform, VectorPath};
    /// use roger_layout::{Element, LayoutStyle};
    /// let edge = VectorPath::default().move_to(Point::new(0.0, 0.0)).line_to(Point::new(80.0, 40.0));
    /// let graph = Element::drawing(vec![PaintCommand::Path {
    ///     path: edge.into(),
    ///     fill: None,
    ///     stroke: Some(Stroke::new(1.5, Color::WHITE)),
    /// }])
    /// .with_style(LayoutStyle::default().w(80.0).h(40.0));
    /// let canvas = Element::container(roger_core::Role::Canvas)
    ///     .with_style(LayoutStyle::default().w(400.0).h(300.0).clip())
    ///     .with_transform(Transform::new(20.0, 10.0, 1.5))
    ///     .child(graph);
    /// ```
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
        el.kind = ElementKind::Icon { icon, color, size };
        el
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

    /// Native web content that fills this element. See `roger_shell::web`.
    pub fn web(id: impl Into<String>, content: WebContent) -> Self {
        let mut el = Self::container(Role::Region);
        el.kind = ElementKind::Web {
            id: id.into(),
            content,
        };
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
) -> LayoutNode {
    let taffy_style = to_taffy_style(&element.style, element.border);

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
            let built = build_taffy_tree(tree, child);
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

struct EmitContext<'a> {
    measurer: &'a dyn TextMeasurer,
    next_id: u64,
    paint_list: PaintList,
    ui_nodes: Vec<SemanticNode>,
    hit_regions: Vec<HitRegion>,
    web_surfaces: Vec<(usize, WebSurface)>,
}

#[allow(clippy::too_many_arguments)]
fn walk_and_emit(
    tree: &taffy::TaffyTree<LeafMeasure<'_>>,
    element: &Element,
    layout_node: &LayoutNode,
    origin_x: f32,
    origin_y: f32,
    active_clip: Option<Rect>,
    to_screen: Transform,
    ctx: &mut EmitContext<'_>,
) -> NodeId {
    let layout = tree
        .layout(layout_node.taffy_id)
        .expect("layout exists for built node");
    let bounds = Rect::new(
        origin_x + layout.location.x,
        origin_y + layout.location.y,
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
    if element.action.is_some() || element.focusable || element.test_id.is_some() || selectable {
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

    match &element.kind {
        ElementKind::Box | ElementKind::Web { .. } => {}
        ElementKind::Text { text, style } => {
            ctx.paint_list.push(PaintCommand::Text {
                bounds: content_bounds,
                text: text.clone(),
                style: style.clone(),
            });
        }
        ElementKind::RichText { text, select } => {
            ctx.paint_list.push(PaintCommand::RichText {
                bounds: content_bounds,
                text: Arc::clone(text),
                select: select.clone(),
            });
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
        ElementKind::Icon { icon, color, .. } => {
            ctx.paint_list.push(PaintCommand::Icon {
                bounds: content_bounds,
                icon: *icon,
                color: *color,
            });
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

    let mut child_ids = Vec::with_capacity(element.children.len());
    if let ElementKind::RichText { text, .. } = &element.kind {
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
        let child_id = walk_and_emit(
            tree,
            child_el,
            child_layout,
            child_origin.x,
            child_origin.y,
            child_clip,
            child_to_screen,
            ctx,
        );
        child_ids.push(child_id);
    }
    if element.transform.is_some() {
        ctx.paint_list.push(PaintCommand::PopTransform);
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
    if text.spans.iter().all(|s| s.action.is_none()) {
        return;
    }
    let layout = ctx.measurer.layout_rich(text, Some(bounds.width));
    for (idx, span) in text.spans.iter().enumerate() {
        let Some(action) = &span.action else {
            continue;
        };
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
        ctx.ui_nodes.push(SemanticNode {
            id: node_id,
            test_id: None,
            role: Role::Button,
            label: span.text.clone(),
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
                    test_id: None,
                    bounds: visible,
                    action: Some(action.clone()),
                    focusable: true,
                    cursor: CursorKind::Pointer,
                });
            }
        }
    }
}

pub fn compute_frame(root: &Element, viewport: Size, measurer: &dyn TextMeasurer) -> FrameOutput {
    let mut tree: taffy::TaffyTree<LeafMeasure<'_>> = taffy::TaffyTree::new();
    let root_node = build_taffy_tree(&mut tree, root);

    let available_space = taffy::Size {
        width: taffy::AvailableSpace::Definite(viewport.width),
        height: taffy::AvailableSpace::Definite(viewport.height),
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

    let mut ctx = EmitContext {
        measurer,
        next_id: 1,
        paint_list: PaintList::default(),
        ui_nodes: Vec::new(),
        hit_regions: Vec::new(),
        web_surfaces: Vec::new(),
    };

    let root_id = walk_and_emit(&tree, root, &root_node, 0.0, 0.0, None, Transform::IDENTITY, &mut ctx);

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
}
