pub mod content;
pub mod document;
pub mod image_diff;
pub mod interaction;
pub mod features;
pub mod native;
pub mod orbit;
pub mod web;

pub use features::*;
pub use content::{
    BlockBreak, FaceGlyph, ObjectFit, PathSegment, PillLead, RichCluster, RichGlyph, RichLayout,
    RichLine, RichText, Selectable, SpanBox, SpanChip, SpanPill, Stroke, TextSpan, Transform,
    VectorPath,
};
pub use document::{MdEvent, MdViewState};
pub use image_diff::{decode_image_diff_source, encode_image_diff_source, IMAGE_DIFF_PREFIX};
pub use interaction::{
    Anchor, AnchorTo, DragEvent, DragPhase, Ease, EditorBlock, EditorLine, EditorRegion,
    EditorVisualLine, EscapeStop, FocusGroup,
    FocusStop, FrameInteraction, GestureRegion, Gestures, ImeEvent, LayerKind, LayerRegion,
    MotionTarget, NodeSpan, PointerButton, PressGuard, RowWindow, ScrollAxis, ScrollRegion, SubmitKey,
    EditorSpan, Secrecy, TextNode, TextRegion, UiCommand,
};
pub use native::{
    AppUpdateState, AppUpdateStatus, NativeAction, NativeEvent, PerfProcessUsage, PerfSample,
    PickedFile, QuickEntryStatus,
};
pub use orbit::{
    compute_orbit_scene, compute_orbit_stage, compute_orbit_stage_ex, lap_point_for,
    OrbitBotEffect, OrbitBotGeom, OrbitBotInput, OrbitMood, OrbitPlanetGeom, OrbitPlanetInput,
    OrbitPose, OrbitSceneGeom, OrbitSceneParams, OrbitSign, OrbitStageGeom, ARRIVAL_MS, BOT_PIXEL,
    CROWDED_PLANETS, DEPARTURE_MS, FIRST_ANGLE, FLIGHT_MS, FORGE_MS, INNER_RING, NOD_MS,
    ORBIT_EDGE, ORBIT_FILL_PLANETS, ORBIT_TILT, PLANET_NAMES, PLANET_PIXEL, PLANET_RADII,
    PLANET_RINGED, PLANET_STYLE_COUNT, PLANET_TOP_GEAR, QUIET_LAP_SCALE, QUIET_PACE, QUIET_REST,
    ROBOT_TICK_MS, ROGER_NOD_TICKS, ROGER_PIXEL, ROGER_RADIUS,
};
pub use web::{
    occluders_after, DiagramColors, PageExit, WebAuth, WebContent, WebEvent, WebEventKind,
    WebSurface,
};

use roger_protocol::{ApiCommand, StreamCommand, StreamTarget};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

pub const HOT_VIEW_ABI_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn center(self) -> Point {
        Point::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn inset(self, edges: Edges) -> Self {
        Self {
            x: self.x + edges.left,
            y: self.y + edges.top,
            width: (self.width - edges.left - edges.right).max(0.0),
            height: (self.height - edges.top - edges.bottom).max(0.0),
        }
    }

    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        Self::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.x, self.y, self.width, self.height]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Edges {
    pub const fn zero() -> Self {
        Self {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }
    }

    pub const fn all(v: f32) -> Self {
        Self {
            top: v,
            right: v,
            bottom: v,
            left: v,
        }
    }

    pub const fn xy(x: f32, y: f32) -> Self {
        Self {
            top: y,
            right: x,
            bottom: y,
            left: x,
        }
    }

    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CornerRadii {
    pub tl: f32,
    pub tr: f32,
    pub br: f32,
    pub bl: f32,
}

impl CornerRadii {
    pub const fn zero() -> Self {
        Self {
            tl: 0.0,
            tr: 0.0,
            br: 0.0,
            bl: 0.0,
        }
    }

    pub const fn all(r: f32) -> Self {
        Self {
            tl: r,
            tr: r,
            br: r,
            bl: r,
        }
    }

    pub const fn to_array(self) -> [f32; 4] {
        [self.tl, self.tr, self.br, self.bl]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    pub fn from_rgba8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: f32::from(a) / 255.0,
        }
    }

    pub fn with_alpha(self, a: f32) -> Self {
        Self {
            a: a.clamp(0.0, 1.0),
            ..self
        }
    }

    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    pub fn to_premultiplied(self) -> [f32; 4] {
        [self.r * self.a, self.g * self.a, self.b * self.a, self.a]
    }

    pub fn parse_css(input: &str) -> Result<Self, String> {
        let s = input.trim();
        if let Some(hex) = s.strip_prefix('#') {
            return match hex.len() {
                6 => {
                    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|e| e.to_string())?;
                    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|e| e.to_string())?;
                    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|e| e.to_string())?;
                    Ok(Self::from_rgba8(r, g, b, 255))
                }
                8 => {
                    let r = u8::from_str_radix(&hex[0..2], 16).map_err(|e| e.to_string())?;
                    let g = u8::from_str_radix(&hex[2..4], 16).map_err(|e| e.to_string())?;
                    let b = u8::from_str_radix(&hex[4..6], 16).map_err(|e| e.to_string())?;
                    let a = u8::from_str_radix(&hex[6..8], 16).map_err(|e| e.to_string())?;
                    Ok(Self::from_rgba8(r, g, b, a))
                }
                3 => {
                    let r = u8::from_str_radix(&hex[0..1], 16).map_err(|e| e.to_string())? * 17;
                    let g = u8::from_str_radix(&hex[1..2], 16).map_err(|e| e.to_string())? * 17;
                    let b = u8::from_str_radix(&hex[2..3], 16).map_err(|e| e.to_string())? * 17;
                    Ok(Self::from_rgba8(r, g, b, 255))
                }
                _ => Err(format!("invalid hex color: {s}")),
            };
        }
        if let Some(inner) = s.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')) {
            let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
            if parts.len() != 4 {
                return Err(format!("invalid rgba color: {s}"));
            }
            let r: f32 = parts[0].parse().map_err(|_| format!("bad r in {s}"))?;
            let g: f32 = parts[1].parse().map_err(|_| format!("bad g in {s}"))?;
            let b: f32 = parts[2].parse().map_err(|_| format!("bad b in {s}"))?;
            let a: f32 = parts[3].parse().map_err(|_| format!("bad a in {s}"))?;
            return Ok(Self::rgba(
                (r / 255.0).clamp(0.0, 1.0),
                (g / 255.0).clamp(0.0, 1.0),
                (b / 255.0).clamp(0.0, 1.0),
                a.clamp(0.0, 1.0),
            ));
        }
        Err(format!("unsupported color format: {s}"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BorderStyle {
    #[default]
    Solid,
    Dashed,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Border {
    pub width: f32,
    pub color: Color,
    #[serde(default)]
    pub style: BorderStyle,
}

impl Border {
    pub const fn new(width: f32, color: Color) -> Self {
        Self {
            width,
            color,
            style: BorderStyle::Solid,
        }
    }

    pub const fn dashed(width: f32, color: Color) -> Self {
        Self {
            width,
            color,
            style: BorderStyle::Dashed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Shadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

pub const BODY_LETTER_SPACING: f32 = -0.143;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FontKind {
    #[default]
    Sans,
    Mono,
    SansTracked(i16),
    MonoTracked(i16),
}

impl FontKind {
    pub const fn is_mono(self) -> bool {
        matches!(self, Self::Mono | Self::MonoTracked(_))
    }

    pub const fn base(self) -> Self {
        if self.is_mono() {
            Self::Mono
        } else {
            Self::Sans
        }
    }

    pub const fn is_explicit_tracking(self) -> bool {
        matches!(self, Self::SansTracked(_) | Self::MonoTracked(_))
    }

    pub const fn normal(self) -> Self {
        if self.is_mono() {
            Self::MonoTracked(0)
        } else {
            Self::SansTracked(0)
        }
    }

    pub fn tracked(self, px: f32) -> Self {
        let milli = (px * 1000.0)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        if self.is_mono() {
            Self::MonoTracked(milli)
        } else {
            Self::SansTracked(milli)
        }
    }

    pub fn letter_spacing(self) -> f32 {
        match self {
            Self::Sans | Self::Mono => BODY_LETTER_SPACING,
            Self::SansTracked(m) | Self::MonoTracked(m) => f32::from(m) * 0.001,
        }
    }

    pub const fn cache_key(self) -> u64 {
        match self {
            Self::Sans => 0,
            Self::Mono => 1,
            Self::SansTracked(m) => 2 | ((m as u16 as u64) << 2),
            Self::MonoTracked(m) => 3 | ((m as u16 as u64) << 2),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FontWeight {
    #[default]
    Regular,
    Medium,
    SemiBold,
    Bold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub font: FontKind,
    pub size: f32,
    pub weight: FontWeight,
    pub line_height: f32,
    pub color: Color,
    pub align: TextAlign,
    pub wrap: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            font: FontKind::Sans,
            size: 13.0,
            weight: FontWeight::Regular,
            line_height: 1.45,
            color: Color::WHITE,
            align: TextAlign::Left,
            wrap: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    pub line_count: usize,
}

pub trait TextMeasurer: Send + Sync {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> TextMetrics;

    fn layout_rich(&self, text: &RichText, max_width: Option<f32>) -> Arc<RichLayout> {
        let style = TextStyle {
            size: text.size,
            weight: text.weight,
            line_height: text.line_height,
            wrap: text.wrap,
            ..TextStyle::default()
        };
        let metrics = self.measure(&text.plain_text(), &style, max_width);
        Arc::new(RichLayout {
            width: metrics.width,
            height: metrics.height,
            line_height: text.line_height_px(),
            ..RichLayout::default()
        })
    }

    /// why: not sorted for right-to-left text.
    fn caret_offsets(&self, text: &str, style: &TextStyle) -> Vec<f32> {
        let mut x = 0.0;
        let mut offsets = Vec::with_capacity(text.len() + 1);
        offsets.push(x);
        for ch in text.chars() {
            x += self
                .measure(ch.encode_utf8(&mut [0; 4]), style, None)
                .width;
            offsets.push(x);
        }
        offsets
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ApproxTextMeasurer;

impl TextMeasurer for ApproxTextMeasurer {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> TextMetrics {
        let char_w = if style.font.is_mono() {
            style.size * 0.60
        } else {
            style.size * 0.54
        };
        let line_h = (style.size * style.line_height).max(1.0);
        if text.is_empty() {
            return TextMetrics {
                width: 0.0,
                height: line_h,
                line_count: 1,
            };
        }
        let mut lines = 0usize;
        let mut widest = 0.0f32;
        for raw_line in text.split('\n') {
            if !style.wrap {
                let w = raw_line.chars().count() as f32 * char_w;
                widest = widest.max(w);
                lines += 1;
                continue;
            }
            if let Some(limit) = max_width {
                if limit > char_w {
                    let max_chars = ((limit / char_w).floor() as usize).max(1);
                    let mut current_len = 0usize;
                    let mut line_started = false;
                    for word in raw_line.split_whitespace() {
                        let wlen = word.chars().count();
                        if !line_started {
                            current_len = wlen;
                            line_started = true;
                        } else if current_len + 1 + wlen <= max_chars {
                            current_len += 1 + wlen;
                        } else {
                            widest = widest.max(current_len as f32 * char_w);
                            lines += 1;
                            current_len = wlen;
                        }
                    }
                    widest = widest.max(current_len as f32 * char_w);
                    lines += 1;
                    continue;
                }
            }
            let w = raw_line.chars().count() as f32 * char_w;
            widest = widest.max(w);
            lines += 1;
        }
        let line_count = lines.max(1);
        TextMetrics {
            width: widest.min(max_width.unwrap_or(f32::INFINITY)),
            height: line_count as f32 * line_h,
            line_count,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PositionedGlyph {
    pub ch: char,
    pub font: FontKind,
    pub weight: FontWeight,
    pub px_size: u16,
    pub x: f32,
    pub y: f32,
    pub shaped: Option<FaceGlyph>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RasterizedGlyph {
    pub width: u32,
    pub height: u32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub advance: f32,
    pub alpha: Vec<u8>,
    pub is_color: bool,
}

pub trait GlyphRasterizer: Send + Sync {
    fn layout_text(
        &self,
        text: &str,
        style: &TextStyle,
        bounds: Rect,
        scale_factor: f32,
    ) -> Vec<PositionedGlyph>;
    fn rasterize_glyph(
        &self,
        ch: char,
        font: FontKind,
        weight: FontWeight,
        px_size: u16,
    ) -> Option<RasterizedGlyph>;

    fn rasterize_shaped(
        &self,
        _glyph: FaceGlyph,
        _weight: FontWeight,
        _px_size: u16,
    ) -> Option<RasterizedGlyph> {
        None
    }

    fn layout_rich_glyphs(&self, _text: &RichText, _max_width: f32) -> Arc<RichLayout> {
        Arc::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IconKind {
    Sparkle,
    Check,
    X,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    Plus,
    Send,
    ArrowUp,
    Stop,
    Settings,
    Folder,
    GitBranch,
    Bolt,
    Sun,
    Moon,
    Refresh,
    Dot,
    AlertTriangle,
    Info,
    Terminal,
    Layers,
    Paperclip,
    Cpu,
    MessageSquare,
    Flag,
    Edit,
    ExternalLink,
    RotateCcw,
    Activity,
    Grid,
    Share,
    Orbit,
    Database,
    Lock,
    Eye,
    EyeOff,
    Clock,
    Linear,
    CircleDot,
    ArrowUpRight,
    TicketBacklog,
    TicketInReview,
    TicketTodo,
    ListChecks,
    GitCompare,
    Play,
    FileText,
    Filter,
    CheckBold,
    TicketTriage,
    TicketInProgress,
    TicketDone,
    TicketCancelled,
    TicketUnknown,
    AlertCircle,
    Archive,
    ArrowDown,
    ArrowDownToLine,
    ArrowLeft,
    ArrowRight,
    ArrowUpCircle,
    ArrowUpDown,
    Bot,
    Box,
    CheckCircle2,
    ChevronsDownUp,
    ChevronsUpDown,
    CircleAlert,
    CircleCheck,
    Cloud,
    Code,
    Columns2,
    Command,
    Copy,
    CornerDownLeft,
    Crosshair,
    Download,
    FileArchive,
    FileCode2,
    FileMinus2,
    FilePlus2,
    FileQuestion,
    FileSearch,
    Film,
    FolderGit2,
    FolderOpen,
    Gauge,
    GitCommitHorizontal,
    GitFork,
    GitMerge,
    Hash,
    History,
    Hourglass,
    Image,
    ImageOff,
    KeyRound,
    Keyboard,
    LayoutTemplate,
    Lightbulb,
    Link2,
    Loader2,
    LogIn,
    MapPin,
    Maximize,
    Maximize2,
    MessageSquarePlus,
    MessageSquareText,
    MessageSquareWarning,
    MessagesSquare,
    Minimize2,
    Minus,
    Monitor,
    MousePointer2,
    Music,
    Network,
    OctagonAlert,
    Package,
    PanelBottom,
    PanelLeftClose,
    Pause,
    Plug,
    Quote,
    Redo2,
    Repeat,
    RotateCw,
    Save,
    Scan,
    Search,
    Server,
    Settings2,
    ShieldAlert,
    ShieldCheck,
    ShieldQuestion,
    SlidersHorizontal,
    Smartphone,
    Square,
    SquareKanban,
    Tablet,
    Tag,
    Ticket,
    Trash2,
    Type,
    Undo2,
    Upload,
    User,
    WifiOff,
    Workflow,
    WrapText,
    Wrench,
    ZoomIn,
    ZoomOut,
    BrandClaude,
    BrandGemini,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum RobotFace {
    #[default]
    Idle,
    Starting,
    Working,
    NeedsYou,
    Review,
    Done,
    Failed,
    Asleep,
    RogerThat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PixelSpriteKind {
    RogerAppIcon,
    OrbitRoger {
        face: RobotFace,
        tick: u32,
        centered: bool,
        reduced: bool,
    },
    CrewBot(u8),
    CrewSprite {
        bot: u8,
        palette: u8,
        face: RobotFace,
        tick: u32,
        calm: bool,
        centered: bool,
        reduced: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CanvasMode {
    Cards,
    #[default]
    Orbit25,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CanvasStyle {
    Classic,
    #[default]
    Orbit25,
    Orbit25Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SettingsSection {
    #[default]
    General,
    Shortcuts,
    Approvals,
    Agents,
    McpServers,
    Providers,
    Workers,
    Integrations,
}

impl SettingsSection {
    pub const ALL: [Self; 8] = [
        Self::General,
        Self::Shortcuts,
        Self::Approvals,
        Self::Agents,
        Self::McpServers,
        Self::Providers,
        Self::Workers,
        Self::Integrations,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Shortcuts => "shortcuts",
            Self::Approvals => "approvals",
            Self::Agents => "agents",
            Self::McpServers => "mcp",
            Self::Providers => "providers",
            Self::Workers => "workers",
            Self::Integrations => "integrations",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Shortcuts => "Shortcuts",
            Self::Approvals => "Approvals",
            Self::Agents => "Agents",
            Self::McpServers => "MCP Servers",
            Self::Providers => "Models & Providers",
            Self::Workers => "Workers",
            Self::Integrations => "Integrations",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SetupStep {
    #[default]
    Engines,
    Models,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum InspectorTab {
    #[default]
    Activity,
    Diff,
    Impact,
    ReviewGuide,
    Artifacts,
    Run,
}

impl InspectorTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Activity => "Activity",
            Self::Diff => "Diff",
            Self::Impact => "Impact",
            Self::ReviewGuide => "Review guide",
            Self::Artifacts => "All artifacts",
            Self::Run => "Run",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ArtifactViewMode {
    #[default]
    Read,
    SplitEdit,
    Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum PerfDisplayStyle {
    #[default]
    ThreeChip,
    Compact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ThreadsDockView {
    #[default]
    Recent,
    History,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum PaintCommand {
    Rect {
        bounds: Rect,
        radii: CornerRadii,
        fill: Color,
        border: Option<Border>,
        shadow: Option<Shadow>,
    },
    RadialGlow {
        bounds: Rect,
        center: Point,
        radius_x: f32,
        radius_y: f32,
        color: Color,
    },
    Text {
        bounds: Rect,
        text: String,
        style: TextStyle,
    },
    Icon {
        bounds: Rect,
        icon: IconKind,
        color: Color,
        #[serde(default)]
        rotation: f32,
    },
    PixelArt {
        bounds: Rect,
        sprite: PixelSpriteKind,
    },
    Orbit25 {
        bounds: Rect,
        time_sec: f32,
        active_workers: u32,
        dark_mode: bool,
        accent: Color,
        #[serde(default)]
        scene: OrbitSceneParams,
    },
    PushClip {
        bounds: Rect,
    },
    PopClip,
    RichText {
        bounds: Rect,
        text: Arc<RichText>,
        select: Option<Arc<Selectable>>,
    },
    /// why: untrusted content only names an image; only the renderer's resolver reads its bytes.
    Image {
        bounds: Rect,
        source: String,
        fit: ObjectFit,
        radii: CornerRadii,
    },
    Path {
        path: Arc<VectorPath>,
        fill: Option<Color>,
        stroke: Option<Stroke>,
    },
    PushTransform(Transform),
    PopTransform,
    PushOpacity(f32),
    PopOpacity,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PaintList {
    pub commands: Vec<PaintCommand>,
}

impl PaintList {
    pub fn push(&mut self, cmd: PaintCommand) {
        self.commands.push(cmd);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct NodeId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Role {
    Window,
    Region,
    Heading,
    Text,
    Button,
    TabList,
    Tab,
    TabPanel,
    List,
    ListItem,
    TextBox,
    Switch,
    Badge,
    Dialog,
    Canvas,
    Separator,
    CodeBlock,
    Alert,
    Menu,
    MenuItem,
    Tooltip,
    WebPage,
    Status,
    CheckBox,
}

impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Window => "window",
            Self::Region => "region",
            Self::Heading => "heading",
            Self::Text => "text",
            Self::Button => "button",
            Self::TabList => "tablist",
            Self::Tab => "tab",
            Self::TabPanel => "tabpanel",
            Self::List => "list",
            Self::ListItem => "listitem",
            Self::TextBox => "textbox",
            Self::Switch => "switch",
            Self::Badge => "badge",
            Self::Dialog => "dialog",
            Self::Canvas => "canvas",
            Self::Separator => "separator",
            Self::CodeBlock => "codeblock",
            Self::Alert => "alert",
            Self::Menu => "menu",
            Self::MenuItem => "menuitem",
            Self::Tooltip => "tooltip",
            Self::WebPage => "webpage",
            Self::Status => "status",
            Self::CheckBox => "checkbox",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SemanticNode {
    pub id: NodeId,
    pub test_id: Option<String>,
    pub role: Role,
    pub label: String,
    pub value: Option<String>,
    pub bounds: Rect,
    pub focused: bool,
    pub selected: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub children: Vec<NodeId>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiTree {
    pub root: NodeId,
    pub nodes: Vec<SemanticNode>,
}

impl UiTree {
    pub fn get(&self, id: NodeId) -> Option<&SemanticNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn find_by_test_id(&self, test_id: &str) -> Option<&SemanticNode> {
        self.nodes
            .iter()
            .find(|n| n.test_id.as_deref() == Some(test_id))
    }

    pub fn find_by_label(&self, label: &str) -> Option<&SemanticNode> {
        self.nodes.iter().find(|n| n.label == label)
    }

    pub fn format_indented(&self) -> String {
        self.format_indented_inner(false)
    }

    pub fn format_indented_with_bounds(&self) -> String {
        self.format_indented_inner(true)
    }

    fn format_indented_inner(&self, with_bounds: bool) -> String {
        let map: HashMap<NodeId, &SemanticNode> = self.nodes.iter().map(|n| (n.id, n)).collect();
        let mut out = String::new();
        fn write_node(
            id: NodeId,
            depth: usize,
            with_bounds: bool,
            map: &HashMap<NodeId, &SemanticNode>,
            out: &mut String,
        ) {
            let Some(node) = map.get(&id) else {
                return;
            };
            for _ in 0..depth {
                out.push_str("  ");
            }
            out.push_str("- ");
            out.push_str(node.role.name());
            if !node.label.is_empty() {
                out.push_str(" \"");
                out.push_str(&node.label.replace('\n', " "));
                out.push('"');
            }
            if let Some(tid) = &node.test_id {
                out.push_str(" [id=");
                out.push_str(tid);
                out.push(']');
            }
            if let Some(val) = &node.value {
                if !val.is_empty() {
                    out.push_str(" value=\"");
                    out.push_str(&val.replace('\n', " "));
                    out.push('"');
                }
            }
            if node.selected {
                out.push_str(" [selected]");
            }
            if node.focused {
                out.push_str(" [focused]");
            }
            if let Some(c) = node.checked {
                out.push_str(if c { " [checked]" } else { " [unchecked]" });
            }
            if node.disabled {
                out.push_str(" [disabled]");
            }
            if with_bounds {
                use std::fmt::Write as _;
                let _ = write!(
                    out,
                    " @({:.2},{:.2} {:.2}x{:.2})",
                    node.bounds.x, node.bounds.y, node.bounds.width, node.bounds.height
                );
            }
            out.push('\n');
            for child in &node.children {
                write_node(*child, depth + 1, with_bounds, map, out);
            }
        }
        write_node(self.root, 0, with_bounds, &map, &mut out);
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CursorKind {
    #[default]
    Default,
    Pointer,
    Text,
    Grab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum AccentName {
    #[default]
    Indigo,
    Blue,
    Graphite,
    Amber,
}

impl AccentName {
    pub fn cycle(self) -> Self {
        match self {
            Self::Indigo => Self::Blue,
            Self::Blue => Self::Graphite,
            Self::Graphite => Self::Amber,
            Self::Amber => Self::Indigo,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Indigo => "Indigo",
            Self::Blue => "Blue",
            Self::Graphite => "Graphite",
            Self::Amber => "Amber",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "indigo" => Some(Self::Indigo),
            "blue" => Some(Self::Blue),
            "graphite" => Some(Self::Graphite),
            "amber" => Some(Self::Amber),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TaskFilter {
    #[default]
    All,
    Active,
    NeedsAction,
    Completed,
}

impl TaskFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Active => "Active",
            Self::NeedsAction => "Action",
            Self::Completed => "Done",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextInputTarget {
    #[default]
    Launcher,
    CardNote,
    Discuss,
    Inspector,
    SettingsSearch,
    CustomDecision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    Main,
    QuickEntry,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum UiAction {
    NoOp,
    SelectTask(String),
    SelectDeckIndex(usize),
    PrevDeckCard,
    NextDeckCard,
    DismissDeckCard(String),
    SelectDecisionOption {
        decision_id: String,
        option_id: String,
    },
    ApproveDecision {
        decision_id: String,
    },
    ReviseDecision {
        decision_id: String,
    },
    ToggleAutonomous,
    SetTheme(ThemeMode),
    SetAccent(AccentName),
    CycleTheme,
    CycleAccent,
    ReloadTokens,
    ReloadViews,
    ReloadDevBackend,
    FocusComposer,
    FocusInput(TextInputTarget),
    TypeText(String),
    BackspaceInput,
    SubmitActiveInput,
    SubmitComposer,
    ComposerInput(String),
    SetThemeSystem,
    ToggleClaudeAgent,
    ToggleLinearKeyReveal,
    ToggleSlackTokenReveal,
    ToggleDiffFile(String),
    ToggleGuideUnranked,
    ToggleGuideSkip,
    ToggleCardAutonomy(String),
    DenyPermission {
        task_id: String,
        decision_id: String,
    },
    RevokeApproval(String),
    CycleProviderModel(String),
    CycleSetupEffort(String),
    TogglePerfMetric(String),
    StopActiveThread(String),
    SelectSidebarFilter(TaskFilter),
    ToggleQuickEntry,
    SetPlanStep(usize),
    ToggleThreadsDock,
    SetCanvasMode(CanvasMode),
    SetCanvasStyle(CanvasStyle),
    PlanNoteInput(String),
    OpenSettings(SettingsSection),
    CloseSettings,
    SelectSettingsSection(SettingsSection),
    ToggleSettingBool(String),
    OpenSetup(SetupStep),
    CloseSetup,
    SelectModelPreset(String),
    ToggleLinearPane,
    ToggleSlackPanel,
    ToggleRepoPopover,
    SelectProject(Option<String>),
    SetThreadsDockView(ThreadsDockView),
    OpenInspector {
        task_id: String,
        tab: InspectorTab,
    },
    CloseInspector,
    SelectInspectorTab(InspectorTab),
    ToggleInspectorDialogue,
    ToggleDecisionDiscuss,
    AskDiscussPrompt(String),
    TogglePerfPopover,
    SetPerfDisplayStyle(PerfDisplayStyle),
    ToggleThreadGroup(String),
    ToggleSetupOtherTools,
    ToggleInspectorSwitcher,
    SetArtifactViewMode(ArtifactViewMode),
    ToggleAuditSuggestion(String),
    SelectAllAuditSuggestions,
    StartAuditThreads,
    ToggleActionInRepoMenu,
    ActionTaskInRepo {
        source_task_id: String,
        project_id: String,
    },
    ToggleAuditTargetRepoMenu,
    SelectAuditTargetProject(Option<String>),
    OpenBlockedCard(String),
    StartBlockedThread(String),
    ToggleMcpAddTab(String),
    FocusOrbitPlanet(Option<usize>),
    OpenOrbitBot(String),
    ToggleReposPopover,
    ShowToast(String),
    CloseOverlay,
    MergeTask(String),
    AcceptTask(String),
    ArchiveStandaloneChat(String),
    RestoreStandaloneChat(String),
    DiscardStandaloneChat(String),
    SelectStandaloneChat(String),
    ToggleArchivedChatsPopover,
    ToggleSideChatModelPicker,
    SetStandaloneChatModel {
        chat_id: String,
        model_override: Option<String>,
    },
    ScrollChat {
        delta_y: i32,
    },
    JumpChatToBottom,
    WheelZoom {
        factor: f32,
        from_center: Point,
    },
    KeyCaptured {
        id: String,
        key: KeyCode,
        modifiers: Modifiers,
    },
    InputChanged {
        id: String,
        text: String,
    },
    Ui(UiCommand),
    Drag(DragEvent),
    Drop {
        target: String,
        payload: String,
    },
    DropFiles {
        target: String,
        paths: Vec<String>,
    },
    Native(NativeAction),
    Run(Box<ApiCommand>),
    Stream(Box<StreamCommand>),
    StopStream(StreamTarget),
    Feature(Box<FeatureAction>),
    Custom(String),
}

impl UiAction {
    pub fn run(command: impl Into<ApiCommand>) -> Self {
        Self::Run(Box::new(command.into()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HitRegion {
    pub node_id: NodeId,
    pub test_id: Option<String>,
    pub bounds: Rect,
    pub action: Option<UiAction>,
    pub focusable: bool,
    pub cursor: CursorKind,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FrameOutput {
    pub paint_list: PaintList,
    pub ui_tree: UiTree,
    pub hit_regions: Vec<HitRegion>,
    #[serde(default)]
    pub interaction: FrameInteraction,
    #[serde(default)]
    pub web_surfaces: Vec<WebSurface>,
}

impl FrameOutput {
    pub fn hit_test(&self, point: Point) -> Option<&HitRegion> {
        self.hit_regions
            .iter()
            .rev()
            .find(|r| r.bounds.contains(point))
    }

    pub fn action_for_test_id(&self, test_id: &str) -> Option<&UiAction> {
        self.hit_regions
            .iter()
            .rev()
            .find(|r| r.test_id.as_deref() == Some(test_id))
            .and_then(|r| r.action.as_ref())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub cmd: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyCode {
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Char(char),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    PointerMove(Point),
    PointerDown {
        point: Point,
        button: PointerButton,
        modifiers: Modifiers,
    },
    PointerUp {
        point: Point,
        button: PointerButton,
    },
    PointerLeave,
    Scroll {
        delta_x: f32,
        delta_y: f32,
        /// why: trackpads report exact pixels and their own momentum; wheel notches get smoothed.
        precise: bool,
        modifiers: Modifiers,
    },
    TextInput(String),
    KeyDown {
        key: KeyCode,
        modifiers: Modifiers,
    },
    Ime(ImeEvent),
    FilesHover {
        point: Point,
    },
    FilesDrop {
        point: Point,
        paths: Vec<String>,
    },
    FilesLeave,
    PageEntered {
        surface_id: String,
    },
    PageLeft {
        surface_id: String,
        exit: PageExit,
    },
    WindowFocus(bool),
    Resize(Size),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FocusState {
    pub focused_test_id: Option<String>,
    pub hovered_test_id: Option<String>,
    pub escape_stack: Vec<String>,
}

impl FocusState {
    pub fn push_escape(&mut self, id: impl Into<String>) {
        self.escape_stack.push(id.into());
    }

    pub fn pop_escape(&mut self) -> Option<String> {
        self.escape_stack.pop()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResolvedTokens {
    pub theme: ThemeMode,
    pub accent: AccentName,
    pub generation: u64,
    pub bg_sidebar: Color,
    pub bg_chat: Color,
    pub bg_surface: Color,
    pub bg_surface_hover: Color,
    pub bg_surface_active: Color,
    pub bg_track: Color,
    pub bg_track_active: Color,
    pub bg_composer: Color,
    pub bg_elevated: Color,
    pub bg_selected: Color,
    pub sidebar_row_hover: Color,
    pub glass_pill_bg: Color,
    pub border_subtle: Color,
    pub border_medium: Color,
    pub border_strong: Color,
    pub text_primary: Color,
    pub text_strong: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub spark: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub danger_fill: Color,
    pub danger_fill_hover: Color,
    pub merged: Color,
    pub ticket_triage: Color,
    pub ticket_backlog: Color,
    pub ticket_todo: Color,
    pub ticket_in_progress: Color,
    pub ticket_in_review: Color,
    pub ticket_done: Color,
    pub ticket_cancelled: Color,
    pub accent_color: Color,
    pub accent_hover: Color,
    pub accent_soft: Color,
    pub accent_border: Color,
    pub accent_text: Color,
    pub text_on_accent: Color,
    pub focus_ring: Color,
    pub unread_dot: Color,
    pub shadow_pop: Color,
    pub shadow_modal: Color,
    pub shadow_toast: Color,
    pub shadow_pill: Color,
    pub size_2xs: f32,
    pub size_xs: f32,
    pub size_sm: f32,
    pub size_base: f32,
    pub size_ui: f32,
    pub size_md: f32,
    pub size_lg: f32,
    pub line_height: f32,
    pub radius_sm: f32,
    pub radius_md: f32,
    pub radius_lg: f32,
    pub radius_xl: f32,
    pub radius_pill: f32,
    pub row_h: f32,
    pub space_1: f32,
    pub space_2: f32,
    pub space_3: f32,
    pub space_4: f32,
    pub space_5: f32,
    pub space_6: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotViewRenderRequest {
    pub snapshot_json: String,
    pub tokens: ResolvedTokens,
    pub viewport: Size,
    pub mode: ViewMode,
    pub time_sec: f32,
    pub focused_test_id: Option<String>,
    pub hovered_test_id: Option<String>,
    pub hot_reload_generation: u64,
    #[serde(default)]
    pub interaction_json: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToastVariant {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DevBackendState {
    #[default]
    Clean,
    Stale,
    Building,
    Reloading,
    Error,
}

/// why: only the app itself needs a restart to run its new build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DevBuildTarget {
    #[default]
    Backend,
    Views,
    App,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevBackendStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub target: DevBuildTarget,
    #[serde(default)]
    pub state: DevBackendState,
    #[serde(default)]
    pub changed_files: Vec<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub last_reloaded_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevBackendUpdateDisplay {
    pub state: DevBackendState,
    pub busy: bool,
    pub is_error: bool,
    pub label: String,
    pub error: Option<String>,
    pub tooltip: String,
    pub aria_label: String,
}

/// Returns `None` outside dev mode or when the backend matches disk.
/// Mirrors Roger's `src/lib/devBackendUpdate.ts`.
pub fn derive_dev_backend_update_display(
    status: Option<&DevBackendStatus>,
) -> Option<DevBackendUpdateDisplay> {
    let s = status?;
    if !s.enabled || s.state == DevBackendState::Clean {
        return None;
    }
    let busy = matches!(
        s.state,
        DevBackendState::Building | DevBackendState::Reloading
    );
    let is_error = s.state == DevBackendState::Error;
    let files = if s.changed_files.is_empty() {
        match s.target {
            DevBuildTarget::Backend => "backend source",
            DevBuildTarget::Views => "views source",
            DevBuildTarget::App => "app source",
        }
        .to_string()
    } else {
        s.changed_files.join(", ")
    };
    let label = match (s.state, s.target) {
        (DevBackendState::Building, DevBuildTarget::Backend) => "Building backend…",
        (DevBackendState::Building, DevBuildTarget::Views) => "Building views…",
        (DevBackendState::Building, DevBuildTarget::App) => "Building app…",
        (DevBackendState::Reloading, DevBuildTarget::Backend) => "Reloading backend…",
        (DevBackendState::Reloading, DevBuildTarget::Views) => "Reloading views…",
        (DevBackendState::Reloading, DevBuildTarget::App) => "Restarting app…",
        (DevBackendState::Error, DevBuildTarget::Backend) => "Backend build failed",
        (DevBackendState::Error, DevBuildTarget::Views) => "Views build failed",
        (DevBackendState::Error, DevBuildTarget::App) => "App build failed",
        (DevBackendState::Stale, DevBuildTarget::Backend) => "Backend update",
        (DevBackendState::Stale, DevBuildTarget::Views) => "Views update",
        (DevBackendState::Stale, DevBuildTarget::App) => "Restart app",
        (DevBackendState::Clean, _) => unreachable!(),
    }
    .to_string();
    let error = s.error.clone().filter(|e| is_error && !e.is_empty());
    let tooltip = if is_error {
        let err = error.as_deref().unwrap_or("Build failed");
        format!("{err} — Click to retry")
    } else if busy && s.target != DevBuildTarget::Backend {
        label.clone()
    } else if busy {
        format!("{label} (active chats will resume automatically)")
    } else if s.target == DevBuildTarget::App {
        format!("Changed: {files} — Click to restart the app. The backend keeps running")
    } else {
        format!("Changed: {files} — Click to rebuild, reload & continue active tasks")
    };
    let aria_label = format!("{label}. {tooltip}");
    Some(DevBackendUpdateDisplay {
        state: s.state,
        busy,
        is_error,
        label,
        error,
        tooltip,
        aria_label,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotViewRenderResponse {
    pub frame: FrameOutput,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_rgba_colors() {
        let hex = Color::parse_css("#5e6ad2").unwrap();
        assert!((hex.r - 94.0 / 255.0).abs() < 0.001);
        assert!((hex.g - 106.0 / 255.0).abs() < 0.001);
        assert!((hex.b - 210.0 / 255.0).abs() < 0.001);
        assert!((hex.a - 1.0).abs() < 0.001);

        let rgba = Color::parse_css("rgba(255, 255, 255, 0.068)").unwrap();
        assert!((rgba.r - 1.0).abs() < 0.001);
        assert!((rgba.a - 0.068).abs() < 0.001);
    }

    #[test]
    fn formats_semantic_ui_tree() {
        let tree = UiTree {
            root: NodeId(1),
            nodes: vec![
                SemanticNode {
                    id: NodeId(1),
                    test_id: Some("app-root".into()),
                    role: Role::Window,
                    label: "Roger".into(),
                    value: None,
                    bounds: Rect::new(0.0, 0.0, 1280.0, 800.0),
                    focused: false,
                    selected: false,
                    disabled: false,
                    checked: None,
                    children: vec![NodeId(2)],
                },
                SemanticNode {
                    id: NodeId(2),
                    test_id: Some("send-btn".into()),
                    role: Role::Button,
                    label: "Send".into(),
                    value: None,
                    bounds: Rect::new(10.0, 10.0, 80.0, 32.0),
                    focused: true,
                    selected: false,
                    disabled: false,
                    checked: None,
                    children: vec![],
                },
            ],
        };
        let rendered = tree.format_indented();
        assert!(rendered.contains("- window \"Roger\" [id=app-root]"));
        assert!(rendered.contains("  - button \"Send\" [id=send-btn] [focused]"));
    }

    #[test]
    fn derive_dev_backend_update_display_returns_none_when_missing_disabled_or_clean() {
        assert!(derive_dev_backend_update_display(None).is_none());
        assert!(derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: false,
            state: DevBackendState::Stale,
            ..Default::default()
        }))
        .is_none());
        assert!(derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: true,
            state: DevBackendState::Clean,
            ..Default::default()
        }))
        .is_none());
    }

    #[test]
    fn derive_dev_backend_update_display_formats_stale_busy_and_error_states() {
        let with_files = derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: true,
            state: DevBackendState::Stale,
            changed_files: vec!["src/main.rs".into(), "Cargo.toml".into()],
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(with_files.state, DevBackendState::Stale);
        assert!(!with_files.busy);
        assert!(!with_files.is_error);
        assert_eq!(with_files.label, "Backend update");
        assert_eq!(
            with_files.tooltip,
            "Changed: src/main.rs, Cargo.toml — Click to rebuild, reload & continue active tasks"
        );
        assert_eq!(
            with_files.aria_label,
            "Backend update. Changed: src/main.rs, Cargo.toml — Click to rebuild, reload & continue active tasks"
        );

        let without_files = derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: true,
            state: DevBackendState::Stale,
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(
            without_files.tooltip,
            "Changed: backend source — Click to rebuild, reload & continue active tasks"
        );

        let building = derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: true,
            state: DevBackendState::Building,
            ..Default::default()
        }))
        .unwrap();
        assert!(building.busy);
        assert!(!building.is_error);
        assert_eq!(building.label, "Building backend…");
        assert_eq!(
            building.tooltip,
            "Building backend… (active chats will resume automatically)"
        );

        let reloading = derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: true,
            state: DevBackendState::Reloading,
            ..Default::default()
        }))
        .unwrap();
        assert!(reloading.busy);
        assert!(!reloading.is_error);
        assert_eq!(reloading.label, "Reloading backend…");
        assert_eq!(
            reloading.tooltip,
            "Reloading backend… (active chats will resume automatically)"
        );

        let with_error = derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: true,
            state: DevBackendState::Error,
            error: Some("cargo exited with code 101".into()),
            ..Default::default()
        }))
        .unwrap();
        assert!(!with_error.busy);
        assert!(with_error.is_error);
        assert_eq!(with_error.label, "Backend build failed");
        assert_eq!(
            with_error.tooltip,
            "cargo exited with code 101 — Click to retry"
        );

        let without_error = derive_dev_backend_update_display(Some(&DevBackendStatus {
            enabled: true,
            state: DevBackendState::Error,
            error: None,
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(without_error.tooltip, "Build failed — Click to retry");
    }

    #[test]
    fn derive_dev_backend_update_display_offers_an_app_restart_and_names_what_failed() {
        let display = |target, state, error: Option<&str>| {
            derive_dev_backend_update_display(Some(&DevBackendStatus {
                enabled: true,
                target,
                state,
                changed_files: vec!["lib.rs".into()],
                error: error.map(Into::into),
                ..Default::default()
            }))
            .unwrap()
        };
        let restart = display(DevBuildTarget::App, DevBackendState::Stale, None);
        assert_eq!(restart.label, "Restart app");
        assert_eq!(
            restart.tooltip,
            "Changed: lib.rs — Click to restart the app. The backend keeps running"
        );
        let failed = display(DevBuildTarget::Views, DevBackendState::Error, Some("error[E0425]"));
        assert_eq!(failed.label, "Views build failed");
        assert_eq!(failed.error.as_deref(), Some("error[E0425]"));
    }
}
