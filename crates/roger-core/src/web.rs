use crate::{PaintCommand, Rect, Size, Transform};
use serde::{Deserialize, Serialize};

/// why: the token never appears in a frame; the shell adds it only for the backend's own origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum WebAuth {
    #[default]
    None,
    Backend,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebContent {
    /// why: untrusted markup, so it runs in an opaque origin without network access.
    Html { html: String },
    /// why: `auth` covers the first request only.
    Url { url: String, auth: WebAuth },
    Media {
        url: String,
        title: String,
        auth: WebAuth,
    },
    Diagram {
        source: String,
        title: String,
        dark: bool,
        colors: DiagramColors,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct DiagramColors {
    pub background: String,
    pub surface: String,
    pub border: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub danger: String,
}

fn default_web_zoom() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebSurface {
    /// why: page state survives only while consecutive frames declare this id with equal content.
    pub id: String,
    pub content: WebContent,
    pub bounds: Rect,
    #[serde(default)]
    pub clip: Option<Rect>,
    #[serde(default)]
    pub occluders: Vec<Rect>,
    #[serde(default)]
    pub corner_radius: f32,
    #[serde(default = "default_web_zoom")]
    pub zoom: f32,
}

impl WebSurface {
    pub fn visible_rect(&self, viewport: Size) -> Rect {
        let on_screen = self
            .bounds
            .intersect(Rect::new(0.0, 0.0, viewport.width, viewport.height));
        match self.clip {
            Some(clip) => on_screen.intersect(clip),
            None => on_screen,
        }
    }

    pub fn visible_regions(&self, viewport: Size) -> Vec<Rect> {
        let mut regions = vec![snap(self.visible_rect(viewport))];
        regions.retain(|r| !is_empty(*r));
        for hole in &self.occluders {
            let hole = snap_outward(*hole);
            regions = regions
                .into_iter()
                .flat_map(|region| subtract(region, hole))
                .collect();
        }
        regions
    }
}

fn is_empty(rect: Rect) -> bool {
    rect.width <= 0.0 || rect.height <= 0.0
}

fn from_edges(left: f32, top: f32, right: f32, bottom: f32) -> Rect {
    Rect::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
}

fn snap(rect: Rect) -> Rect {
    from_edges(
        rect.x.round(),
        rect.y.round(),
        rect.right().round(),
        rect.bottom().round(),
    )
}

// why: neighbouring regions that meet between two pixels leave a visible seam when they are masked.
fn snap_outward(rect: Rect) -> Rect {
    from_edges(
        rect.x.floor(),
        rect.y.floor(),
        rect.right().ceil(),
        rect.bottom().ceil(),
    )
}

fn subtract(region: Rect, hole: Rect) -> Vec<Rect> {
    let cut = region.intersect(hole);
    if is_empty(cut) {
        return vec![region];
    }
    [
        from_edges(region.x, region.y, region.right(), cut.y),
        from_edges(region.x, cut.bottom(), region.right(), region.bottom()),
        from_edges(region.x, cut.y, cut.x, cut.bottom()),
        from_edges(cut.right(), cut.y, region.right(), cut.bottom()),
    ]
    .into_iter()
    .filter(|r| !is_empty(*r))
    .collect()
}

pub fn occluders_after(commands: &[PaintCommand], from: usize, area: Rect) -> Vec<Rect> {
    let mut clips: Vec<Rect> = Vec::new();
    let mut transforms = vec![Transform::IDENTITY];
    let mut found: Vec<Rect> = Vec::new();
    for (index, command) in commands.iter().enumerate() {
        let to_screen = transforms.last().copied().unwrap_or(Transform::IDENTITY);
        match command {
            PaintCommand::PushTransform(inner) => transforms.push(to_screen.then(*inner)),
            PaintCommand::PopTransform => {
                transforms.pop();
            }
            PaintCommand::PushClip { bounds } => clips.push(to_screen.apply_rect(*bounds)),
            PaintCommand::PopClip => {
                clips.pop();
            }
            _ if index < from => {}
            _ => {
                let Some(painted) = opaque_bounds(command) else {
                    continue;
                };
                let painted = to_screen.apply_rect(painted);
                let painted = clips
                    .last()
                    .map_or(painted, |clip| painted.intersect(*clip))
                    .intersect(area);
                let is_covered = found.iter().any(|seen| seen.intersect(painted) == painted);
                if !is_empty(painted) && !is_covered {
                    found.push(painted);
                }
            }
        }
    }
    found
}

fn opaque_bounds(command: &PaintCommand) -> Option<Rect> {
    match command {
        // why: a border on its own, such as a focus ring around the page, must not blank the page.
        PaintCommand::Rect { bounds, fill, .. } => (fill.a > 0.0).then_some(*bounds),
        PaintCommand::Text { bounds, .. }
        | PaintCommand::Icon { bounds, .. }
        | PaintCommand::PixelArt { bounds, .. }
        | PaintCommand::Orbit25 { bounds, .. }
        | PaintCommand::RichText { bounds, .. }
        | PaintCommand::Image { bounds, .. } => Some(*bounds),
        // why: the bounding box of a stroked line can span the whole page, so only fills hide it.
        PaintCommand::Path { path, fill, .. } => {
            fill.filter(|fill| fill.a > 0.0).and_then(|_| path.bounds())
        }
        PaintCommand::RadialGlow { .. }
        | PaintCommand::PushClip { .. }
        | PaintCommand::PopClip
        | PaintCommand::PushTransform(_)
        | PaintCommand::PopTransform
        | PaintCommand::PushOpacity(_)
        | PaintCommand::PopOpacity => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebEvent {
    pub surface_id: String,
    pub kind: WebEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebEventKind {
    Loaded,
    Failed(String),
    /// why: sent by the page with `parent.postMessage`, so it is untrusted.
    Message(String),
    Entered,
    Left(PageExit),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageExit {
    Next,
    Previous,
    Escape,
    Other,
}
