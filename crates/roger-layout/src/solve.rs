use crate::editor;
use crate::element::{is_layer, Element, ElementKind};
use crate::interact::EditorSpec;
use crate::style::{Align, Dim, Direction, Justify, LayoutStyle};
use roger_core::{Border, Edges, RichText, Size, TextMeasurer, TextStyle};
use taffy::prelude::TaffyAuto;

pub(crate) enum LeafMeasure<'a> {
    Text {
        text: &'a str,
        style: &'a TextStyle,
        max_lines: Option<usize>,
    },
    Rich {
        text: &'a RichText,
        max_lines: Option<usize>,
    },
    Image(Size),
    Icon { size: f32 },
    PixelArt { size: f32 },
    Editor(&'a EditorSpec),
}

pub(crate) struct LayoutNode {
    pub(crate) taffy_id: taffy::NodeId,
    pub(crate) children: Vec<LayoutNode>,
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
        flex_wrap: if style.flex_wrap {
            taffy::FlexWrap::Wrap
        } else {
            taffy::FlexWrap::NoWrap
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
                        max_lines: element.style.max_lines,
                    },
                )
                .expect("taffy leaf allocation"),
            ElementKind::RichText { text, .. } => tree
                .new_leaf_with_context(
                    taffy_style,
                    LeafMeasure::Rich {
                        text,
                        max_lines: element.style.max_lines,
                    },
                )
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

pub(crate) fn layout_tree<'a>(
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
                    Some(LeafMeasure::Text {
                        text,
                        style,
                        max_lines,
                    }) => {
                        let max_width = known_dimensions.width.or_else(|| match available.width {
                            taffy::AvailableSpace::Definite(w) => Some(w.max(0.0)),
                            taffy::AvailableSpace::MinContent => Some(0.0),
                            taffy::AvailableSpace::MaxContent => None,
                        });
                        let metrics = measurer.measure(text, style, max_width);
                        let height = if let Some(limit) = max_lines {
                            let line_h = (style.size * style.line_height).max(1.0);
                            let capped_lines = metrics.line_count.min((*limit).max(1)).max(1);
                            capped_lines as f32 * line_h
                        } else {
                            metrics.height
                        };
                        taffy::Size {
                            width: metrics.width,
                            height,
                        }
                    }
                    Some(LeafMeasure::Rich { text, max_lines }) => {
                        let max_width = known_dimensions.width.or(match available.width {
                            taffy::AvailableSpace::Definite(w) => Some(w.max(0.0)),
                            taffy::AvailableSpace::MinContent => Some(0.0),
                            taffy::AvailableSpace::MaxContent => None,
                        });
                        let layout = measurer.layout_rich(text, max_width);
                        let height = if let Some(limit) = max_lines {
                            let line_h = layout.line_height.max(1.0);
                            let line_count = if !layout.lines.is_empty() {
                                layout.lines.len()
                            } else {
                                (layout.height / line_h).round().max(1.0) as usize
                            };
                            let capped_lines = line_count.min((*limit).max(1)).max(1);
                            capped_lines as f32 * line_h
                        } else {
                            layout.height
                        };
                        taffy::Size {
                            width: layout.width,
                            height,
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
