//! Plain data shared by layout, views and the interaction controller.
//!
//! The split: [`FrameInteraction`] is *per-frame geometry*, rebuilt by every layout and never
//! kept. What must outlive a frame (carets, scroll offsets, open popovers) lives in
//! `roger_kit::Interaction`, which reads this geometry to interpret the next event.

use crate::{Color, CornerRadii, HitRegion, NodeId, Point, Rect, Role, Size, TextStyle, UiAction};
use serde::{Deserialize, Serialize};

/// The ids of a node and all its descendants. Ids are handed out in pre-order, so a subtree is
/// always one contiguous range.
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

/// What a popover is attached to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Anchor {
    Node(String),
    Point(Point),
}

/// How an action asks for an anchor; `Pointer` resolves to where the pointer is right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AnchorTo {
    Node(String),
    Pointer,
}

/// Requests a view sends to the toolkit instead of to `AppState`.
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
    /// Replaces `range` (byte offsets) in an editor, or its selection when `range` is `None`.
    InsertText {
        id: String,
        text: String,
        range: Option<(usize, usize)>,
    },
    ClearSelection,
    /// Hides the completion list for the word being typed in this editor.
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

/// A captured drag. `dx`/`dy` are totals since the press, so rounding never accumulates.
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
    /// Text being composed, with the input method's own caret or clause as byte offsets into it.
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
    pub rows: Option<RowWindow>,
}

/// The rows of a virtualized list that were laid out this frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RowWindow {
    pub first: usize,
    pub count: usize,
    pub estimate: f32,
    /// Measured heights of rows `first..`.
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

/// One visual line; `start..end` are byte offsets and exclude the newline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditorLine {
    pub start: usize,
    pub end: usize,
    /// True when the line ended because it was too wide, not at a newline.
    pub wrapped: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SubmitKey {
    /// Enter submits, Shift+Enter inserts a newline (multiline fields).
    #[default]
    Enter,
    /// Cmd+Enter submits, Enter inserts a newline.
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
    /// The application's value for this frame. `None` means the toolkit owns the text.
    pub value: Option<String>,
    pub viewport: Rect,
    pub scroll: Point,
    pub content: Size,
    pub line_height: f32,
    pub lines: Vec<EditorLine>,
    /// What is on screen, including text still being composed.
    pub display_text: String,
    /// Fixed and moving end, as byte offsets into `display_text`.
    pub selection: (usize, usize),
    pub style: TextStyle,
    pub multiline: bool,
    pub submit_key: SubmitKey,
    pub on_submit: Option<UiAction>,
    pub catch_all: bool,
    pub masked: bool,
    pub caret: Rect,
    /// Index of the caret in the paint list, so blinking doesn't need a layout.
    pub caret_command: Option<usize>,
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

/// Arrow keys move focus between the stops inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusGroup {
    pub span: NodeSpan,
    pub horizontal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerKind {
    /// Covers the window, traps focus, closes on Escape or a click on the backdrop.
    Modal,
    /// Anchored, closes on Escape or an outside click.
    Popover,
    /// Anchored, with nothing to click.
    Tooltip,
    /// Covers the window but blocks nothing, such as toasts.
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
    /// Drag source. The string is handed to the drop target; empty for plain captured drags.
    pub drag: Option<String>,
    /// Drop target for payloads starting with this prefix.
    pub accepts: Option<String>,
    pub accepts_files: bool,
    pub tooltip: Option<String>,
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

/// "`key` should be at `target`"; the value moves there from wherever it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionTarget {
    pub key: String,
    /// Starting value the first time `key` is seen.
    pub from: f32,
    pub target: f32,
    pub ms: u32,
    pub ease: Ease,
}

/// Colour and optional background for a byte range of an editor's text.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EditorSpan {
    pub start: usize,
    pub end: usize,
    pub color: Color,
    pub background: Option<Color>,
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

    /// The innermost region under `hit` that satisfies `wants`.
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
