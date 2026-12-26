use crate::{PaintCommand, Rect, Size, Transform};
use serde::{Deserialize, Serialize};

/// Whether a request carries the app's backend token.
///
/// The token never appears in a frame: the shell holds it and adds it only to requests for the
/// backend's own origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum WebAuth {
    #[default]
    None,
    Backend,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebContent {
    /// Untrusted markup. It runs scripts in an opaque origin and cannot make network connections.
    Html { html: String },
    /// A page, such as an artifact preview. `auth` covers the first request only.
    Url { url: String, auth: WebAuth },
    /// A video or audio file, from `http(s)://` or `file://`, in the shell's own player page.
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

/// Native web content placed over a rectangle of the frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebSurface {
    /// The page keeps its state for as long as consecutive frames declare this id with equal content.
    pub id: String,
    pub content: WebContent,
    pub bounds: Rect,
    #[serde(default)]
    pub clip: Option<Rect>,
    /// Areas that later paint covers, such as a popover drawn over the page.
    #[serde(default)]
    pub occluders: Vec<Rect>,
    #[serde(default)]
    pub corner_radius: f32,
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

    /// The visible area as non-overlapping rectangles, with every occluder cut out.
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

/// Finds what `commands[from..]` paints over `area`.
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
        | PaintCommand::PopTransform => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebEvent {
    pub surface_id: String,
    pub kind: WebEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebEventKind {
    Loaded,
    Failed(String),
    /// JSON the page sent with `parent.postMessage`. It is untrusted.
    Message(String),
    /// The page has the keyboard now.
    Entered,
    Left(PageExit),
}

/// How the keyboard left a page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageExit {
    /// Tab on the last element of the page.
    Next,
    /// Shift+Tab on the first one.
    Previous,
    /// Escape, when the page had no use for it.
    Escape,
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, CornerRadii, Point, VectorPath};

    const VIEWPORT: Size = Size::new(800.0, 600.0);

    fn surface(bounds: Rect, clip: Option<Rect>, occluders: Vec<Rect>) -> WebSurface {
        WebSurface {
            id: "s".into(),
            content: WebContent::Html {
                html: String::new(),
            },
            bounds,
            clip,
            occluders,
            corner_radius: 0.0,
        }
    }

    fn filled(bounds: Rect, alpha: f32) -> PaintCommand {
        PaintCommand::Rect {
            bounds,
            radii: CornerRadii::zero(),
            fill: Color::WHITE.with_alpha(alpha),
            border: None,
            shadow: None,
        }
    }

    fn area(regions: &[Rect]) -> f32 {
        regions.iter().map(|r| r.width * r.height).sum()
    }

    #[test]
    fn visible_rect_is_clipped_by_the_viewport_and_the_scroll_container() {
        let scrolled = surface(
            Rect::new(100.0, -50.0, 900.0, 400.0),
            Some(Rect::new(120.0, 40.0, 300.0, 200.0)),
            vec![],
        );
        assert_eq!(
            scrolled.visible_rect(VIEWPORT),
            Rect::new(120.0, 40.0, 300.0, 200.0)
        );
        assert_eq!(scrolled.visible_regions(VIEWPORT).len(), 1);

        let scrolled_away = surface(
            Rect::new(100.0, 700.0, 100.0, 100.0),
            Some(Rect::new(0.0, 0.0, 800.0, 600.0)),
            vec![],
        );
        assert!(scrolled_away.visible_regions(VIEWPORT).is_empty());
    }

    #[test]
    fn overlapping_occluders_leave_disjoint_regions_that_add_up() {
        let covered = surface(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            None,
            vec![
                Rect::new(20.0, 20.0, 40.0, 40.0),
                Rect::new(40.0, 40.0, 40.0, 40.0),
            ],
        );
        let regions = covered.visible_regions(VIEWPORT);
        assert_eq!(area(&regions), 10_000.0 - (1_600.0 + 1_600.0 - 400.0));
        for (i, a) in regions.iter().enumerate() {
            for b in &regions[i + 1..] {
                assert!(is_empty(a.intersect(*b)), "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn a_scrim_over_everything_hides_the_surface() {
        let hidden = surface(
            Rect::new(10.0, 10.0, 100.0, 100.0),
            None,
            vec![Rect::new(0.0, 0.0, 800.0, 600.0)],
        );
        assert!(hidden.visible_regions(VIEWPORT).is_empty());
    }

    #[test]
    fn occluders_count_only_later_visible_paint_inside_its_clip() {
        let page = Rect::new(0.0, 0.0, 100.0, 100.0);
        let commands = vec![
            filled(page, 1.0),
            PaintCommand::PushClip {
                bounds: Rect::new(0.0, 0.0, 50.0, 100.0),
            },
            filled(Rect::new(40.0, 10.0, 40.0, 10.0), 1.0),
            PaintCommand::PopClip,
            filled(page, 0.0),
            filled(Rect::new(42.0, 12.0, 4.0, 4.0), 1.0),
            filled(Rect::new(200.0, 0.0, 10.0, 10.0), 1.0),
        ];
        assert_eq!(
            occluders_after(&commands, 1, page),
            vec![Rect::new(40.0, 10.0, 10.0, 10.0)]
        );
    }

    #[test]
    fn occluders_follow_transforms_and_ignore_stroked_lines() {
        let line = VectorPath::polyline([Point::new(0.0, 0.0), Point::new(300.0, 300.0)]);
        let commands = [
            PaintCommand::PushTransform(Transform::new(100.0, 50.0, 2.0)),
            filled(Rect::new(10.0, 10.0, 20.0, 20.0), 1.0),
            PaintCommand::PopTransform,
            PaintCommand::Path {
                path: line.into(),
                fill: None,
                stroke: Some(crate::Stroke::new(1.0, Color::WHITE)),
            },
        ];
        assert_eq!(
            occluders_after(&commands, 0, Rect::new(0.0, 0.0, 800.0, 600.0)),
            [Rect::new(120.0, 70.0, 40.0, 40.0)]
        );
    }
}
