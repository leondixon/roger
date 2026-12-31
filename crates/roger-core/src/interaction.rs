//! why: layout rebuilds frame geometry; what must outlive it lives in `roger_kit::Interaction`.

use crate::{
    Color, CornerRadii, FontKind, FontWeight, HitRegion, LiveCommand, NodeId, Point, Rect,
    RichCluster, Role, Size, TextStyle, UiAction,
};
use serde::{Deserialize, Serialize};

/// why: ids are handed out in pre-order, so a subtree is always one contiguous range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NodeSpan {
    pub first: u64,
    pub last: u64,
}

impl NodeSpan {
    pub fn contains(self, id: NodeId) -> bool {
        id.0 >= self.first && id.0 <= self.last
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Anchor {
    Node(String),
    Point(Point),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorTo {
    Node(String),
    Pointer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiCommand {
    OpenPopover {
        id: String,
        anchor: AnchorTo,
    },
    TogglePopover {
        id: String,
        anchor: AnchorTo,
    },
    ClosePopover {
        id: String,
    },
    Focus {
        id: String,
    },
    ScrollIntoView {
        id: String,
    },
    ScrollToEnd {
        id: String,
    },
    ScrollToRow {
        id: String,
        row: usize,
    },
    ScrollToText {
        region: String,
        texts: Vec<String>,
    },
    InsertText {
        id: String,
        text: String,
        range: Option<(usize, usize)>,
    },
    ClearSelection,
    DismissTrigger {
        id: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DragPhase {
    Start,
    Move,
    End,
    Cancel,
}

/// why: `dx`/`dy` are totals since the press, so rounding never accumulates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DragEvent {
    pub id: String,
    pub phase: DragPhase,
    pub x: i32,
    pub y: i32,
    pub dx: i32,
    pub dy: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PointerButton {
    #[default]
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImeEvent {
    Preedit {
        text: String,
        cursor: Option<(usize, usize)>,
    },
    Commit(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScrollAxis {
    #[default]
    Vertical,
    Horizontal,
    Both,
}

impl ScrollAxis {
    pub fn vertical(self) -> bool {
        self != Self::Horizontal
    }

    pub fn horizontal(self) -> bool {
        self != Self::Vertical
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScrollRegion {
    pub id: String,
    pub span: NodeSpan,
    pub axis: ScrollAxis,
    pub bounds: Rect,
    pub content: Size,
    pub offset: Point,
    pub thumb_v: Option<Rect>,
    pub thumb_h: Option<Rect>,
    pub pin_key: Option<String>,
    #[serde(default)]
    pub scope_key: Option<String>,
    #[serde(default)]
    pub start_at: Option<String>,
    #[serde(default)]
    pub follow: Option<String>,
    #[serde(default)]
    pub follow_smooth: bool,
    #[serde(default)]
    pub natural_height: f32,
    #[serde(default)]
    pub measure_height: bool,
    #[serde(default)]
    pub on_pull: Option<UiAction>,
    pub rows: Option<RowWindow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowWindow {
    pub first: usize,
    pub count: usize,
    pub estimate: f32,
    pub heights: Vec<f32>,
}

impl ScrollRegion {
    pub fn max_offset(&self) -> Point {
        Point::new(
            (self.content.width - self.bounds.width).max(0.0),
            (self.content.height - self.bounds.height).max(0.0),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorLine {
    pub start: usize,
    pub end: usize,
    pub wrapped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SubmitKey {
    #[default]
    Enter,
    CmdEnter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Secrecy {
    #[default]
    Open,
    Private,
    Masked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorRegion {
    pub id: String,
    pub node: NodeId,
    pub value: Option<String>,
    pub viewport: Rect,
    pub scroll: Point,
    pub content: Size,
    pub line_height: f32,
    pub lines: Vec<EditorLine>,
    pub display_text: String,
    pub selection: (usize, usize),
    pub style: TextStyle,
    pub multiline: bool,
    pub submit_key: SubmitKey,
    pub on_submit: Option<UiAction>,
    pub catch_all: bool,
    pub masked: bool,
    #[serde(default)]
    pub spellcheck: bool,
    #[serde(default)]
    pub supports_formatting: bool,
    #[serde(default)]
    pub visual_lines: Vec<EditorVisualLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slack_people: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cmd_actions: Vec<EditorSpanAction>,
    pub caret: Rect,
    /// why: blinking the caret must not need a layout.
    pub caret_command: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorVisualLine {
    pub start: usize,
    pub end: usize,
    pub wrapped: bool,
    pub x: f32,
    pub y: f32,
    pub height: f32,
    pub clusters: Vec<RichCluster>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EditorBlock {
    pub start: usize,
    pub end: usize,
    pub indent_x: f32,
    pub hanging_indent_x: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub margin_y: f32,
    pub background: Option<Color>,
    pub bar_color: Option<Color>,
    pub radius: f32,
    pub font: Option<FontKind>,
    pub size: Option<f32>,
    pub line_height: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FocusStop {
    pub id: String,
    pub node: NodeId,
    pub role: Role,
    pub bounds: Rect,
    pub clip: Option<Rect>,
    pub radii: CornerRadii,
    pub action: Option<UiAction>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusGroup {
    pub span: NodeSpan,
    pub horizontal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerKind {
    Modal,
    Popover,
    Tooltip,
    Overlay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerRegion {
    pub id: String,
    pub parent: Option<usize>,
    pub span: NodeSpan,
    pub bounds: Rect,
    pub kind: LayerKind,
    pub anchor: Option<Anchor>,
    pub dismiss: Option<UiAction>,
    pub takes_focus: bool,
    pub autofocus: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EscapeStop {
    pub node: NodeId,
    pub action: UiAction,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Gestures {
    pub on_context: Option<UiAction>,
    pub on_double_click: Option<UiAction>,
    pub on_shift_click: Option<UiAction>,
    #[serde(default)]
    pub on_cmd_click: Option<UiAction>,
    pub drag: Option<String>,
    pub accepts: Option<String>,
    pub accepts_files: bool,
    pub zooms: bool,
    pub tooltip: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditorSpanAction {
    pub start: usize,
    pub end: usize,
    pub action: UiAction,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GestureRegion {
    pub id: String,
    pub span: NodeSpan,
    pub gestures: Gestures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Ease {
    Linear,
    #[default]
    Out,
    InOut,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionTarget {
    pub key: String,
    pub from: f32,
    pub target: f32,
    pub ms: u32,
    pub ease: Ease,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EditorSpan {
    pub start: usize,
    pub end: usize,
    pub color: Color,
    pub background: Option<Color>,
    #[serde(default)]
    pub font: Option<FontKind>,
    #[serde(default)]
    pub size: Option<f32>,
    #[serde(default)]
    pub weight: Option<FontWeight>,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub strike: bool,
    #[serde(default)]
    pub pad_x: f32,
    #[serde(default)]
    pub radius: f32,
}

impl EditorSpan {
    pub fn highlight(start: usize, end: usize, color: Color, background: Option<Color>) -> Self {
        Self {
            start,
            end,
            color,
            background,
            font: None,
            size: None,
            weight: None,
            italic: false,
            strike: false,
            pad_x: 0.0,
            radius: 4.0,
        }
    }

    pub fn is_rich(&self) -> bool {
        self.font.is_some()
            || self.size.is_some()
            || self.weight.is_some()
            || self.italic
            || self.strike
            || self.pad_x > 0.0
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameInteraction {
    pub scrolls: Vec<ScrollRegion>,
    pub editors: Vec<EditorRegion>,
    pub stops: Vec<FocusStop>,
    pub groups: Vec<FocusGroup>,
    pub layers: Vec<LayerRegion>,
    pub escapes: Vec<EscapeStop>,
    pub gestures: Vec<GestureRegion>,
    pub motions: Vec<MotionTarget>,
    pub key_captures: Vec<String>,
    #[serde(default)]
    pub texts: Vec<TextNode>,
    #[serde(default)]
    pub text_regions: Vec<TextRegion>,
    #[serde(default)]
    pub press_guards: Vec<PressGuard>,
    #[serde(default)]
    pub live: Vec<LiveCommand>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PressGuard {
    pub id: String,
    pub key: String,
    pub span: NodeSpan,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextNode {
    pub span: NodeSpan,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextRegion {
    pub id: String,
    pub span: NodeSpan,
    pub commands: (usize, usize),
}

impl FrameInteraction {
    pub fn editor(&self, id: &str) -> Option<&EditorRegion> {
        self.editors.iter().find(|e| e.id == id)
    }

    pub fn scroll(&self, id: &str) -> Option<&ScrollRegion> {
        self.scrolls.iter().find(|s| s.id == id)
    }

    pub fn stop(&self, id: &str) -> Option<&FocusStop> {
        self.stops.iter().find(|s| s.id == id)
    }

    pub fn gesture_at(
        &self,
        hit: &HitRegion,
        wants: impl Fn(&Gestures) -> bool,
    ) -> Option<&GestureRegion> {
        self.gestures
            .iter()
            .rev()
            .find(|g| g.span.contains(hit.node_id) && wants(&g.gestures))
    }
}
