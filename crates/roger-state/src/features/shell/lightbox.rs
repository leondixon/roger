use crate::AppState;
use roger_core::{Point, DragEvent, DragPhase, ShellAction, Size, UiAction};
use roger_protocol::Attachment;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const LIGHTBOX_IMAGE: &str = "lightbox-image";

const MIN_ZOOM: f32 = 0.5;
const MAX_ZOOM: f32 = 3.0;
pub const LIGHTBOX_ZOOM_STEP: f32 = 0.25;
const FIT_WIDTH: f32 = 0.82;
const FIT_HEIGHT: f32 = 0.74;
const STAGE_WIDTH: f32 = 0.84;
const STAGE_HEIGHT: f32 = 0.76;

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Loaded {
    pub natural: Option<Size>,
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lightbox {
    images: Vec<Attachment>,
    index: usize,
    zoom: f32,
    pan: (f32, f32),
    pan_from: (f32, f32),
    viewport: Size,
    loaded: HashMap<String, Loaded>,
}

impl Lightbox {
    pub(crate) fn new(images: Vec<Attachment>, index: usize) -> Option<Self> {
        let last = images.len().checked_sub(1)?;
        Some(Self {
            images,
            index: index.min(last),
            zoom: 1.0,
            pan: (0.0, 0.0),
            pan_from: (0.0, 0.0),
            viewport: Size::default(),
            loaded: HashMap::new(),
        })
    }

    pub fn current(&self) -> &Attachment {
        &self.images[self.index]
    }

    pub fn position(&self) -> (usize, usize) {
        (self.index, self.images.len())
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn loaded(&self) -> Loaded {
        self.loaded
            .get(&self.current().url)
            .copied()
            .unwrap_or_default()
    }

    fn fit(&self) -> Option<f32> {
        let natural = self.loaded().natural?;
        let width = self.viewport.width * FIT_WIDTH / natural.width;
        let height = self.viewport.height * FIT_HEIGHT / natural.height;
        Some(width.min(height).min(1.0)).filter(|fit| *fit > 0.0)
    }

    pub fn max_zoom(&self) -> f32 {
        self.fit().map_or(MAX_ZOOM, |fit| MAX_ZOOM.max(1.0 / fit))
    }

    pub fn can_zoom_in(&self) -> bool {
        self.zoom < self.max_zoom()
    }

    pub fn can_zoom_out(&self) -> bool {
        self.zoom > MIN_ZOOM
    }

    pub fn percent(&self) -> i32 {
        (self.zoom * self.fit().unwrap_or(1.0) * 100.0).round() as i32
    }

    pub fn is_actual_size(&self) -> bool {
        self.fit()
            .is_some_and(|fit| (self.zoom - 1.0 / fit).abs() < 0.005)
    }

    pub fn knows_size(&self) -> bool {
        self.fit().is_some()
    }

    pub fn shown(&self, viewport: Size) -> Size {
        match (self.loaded().natural, self.fit()) {
            (Some(natural), Some(fit)) => Size::new(
                (natural.width * fit * self.zoom).round(),
                (natural.height * fit * self.zoom).round(),
            ),
            _ => Size::new(
                viewport.width * FIT_WIDTH * self.zoom,
                viewport.height * FIT_HEIGHT * self.zoom,
            ),
        }
    }

    fn pan_limit(&self) -> (f32, f32) {
        let shown = self.shown(self.viewport);
        (
            ((shown.width - self.viewport.width * STAGE_WIDTH) / 2.0).max(0.0),
            ((shown.height - self.viewport.height * STAGE_HEIGHT) / 2.0).max(0.0),
        )
    }

    pub fn pan(&self) -> (f32, f32) {
        self.pan
    }

    pub fn can_pan(&self) -> bool {
        let (x, y) = self.pan_limit();
        self.knows_size() && (x > 0.0 || y > 0.0)
    }

    fn pan_to(&mut self, x: f32, y: f32) {
        let (max_x, max_y) = self.pan_limit();
        self.pan = (x.clamp(-max_x, max_x), y.clamp(-max_y, max_y));
    }

    fn set_zoom(&mut self, zoom: f32) {
        self.zoom_exactly((zoom * 100.0).round() / 100.0);
    }

    /// why: the point under the pointer stays put, and a trackpad's small steps must add up
    /// rather than be rounded away.
    pub(crate) fn zoom_about(&mut self, factor: f32, from_center: Point) {
        let before = self.zoom;
        self.zoom_exactly(before * factor);
        let shift = 1.0 - self.zoom / before;
        self.pan_to(
            self.pan.0 + from_center.x * shift,
            self.pan.1 + from_center.y * shift,
        );
    }

    fn zoom_exactly(&mut self, zoom: f32) {
        let zoom = zoom.clamp(MIN_ZOOM, self.max_zoom());
        let ratio = zoom / self.zoom;
        self.zoom = zoom;
        self.pan_to(self.pan.0 * ratio, self.pan.1 * ratio);
    }

    fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.pan = (0.0, 0.0);
    }

    pub(crate) fn step(&mut self, by: i32) {
        let count = self.images.len() as i32;
        let index = (self.index as i32 + by).rem_euclid(count) as usize;
        if index != self.index {
            self.index = index;
            self.reset_view();
        }
    }

    pub(crate) fn drag(&mut self, event: &DragEvent) {
        if event.phase == DragPhase::Start {
            self.pan_from = self.pan;
        }
        let (x, y) = self.pan_from;
        match event.phase {
            DragPhase::Cancel => self.pan = self.pan_from,
            _ => self.pan_to(x + event.dx as f32, y + event.dy as f32),
        }
    }

    pub(crate) fn apply(&mut self, action: ShellAction) {
        match action {
            ShellAction::LightboxStep(by) => self.step(by),
            ShellAction::LightboxZoomBy(by) => self.set_zoom(self.zoom + by),
            ShellAction::LightboxZoomScale(factor) => self.set_zoom(self.zoom * factor),
            ShellAction::LightboxFit => self.reset_view(),
            ShellAction::LightboxActualSize => match self.fit() {
                Some(fit) if !self.is_actual_size() => self.set_zoom(1.0 / fit),
                Some(_) => self.reset_view(),
                None => {}
            },
            ShellAction::LightboxMeasured {
                viewport,
                source,
                natural,
                failed,
            } => {
                self.viewport = viewport;
                self.loaded.insert(source, Loaded { natural, failed });
                self.pan_to(self.pan.0, self.pan.1);
            }
            _ => {}
        }
    }
}

impl AppState {
    pub fn lightbox_measurement(
        &self,
        viewport: Size,
        lookup: impl FnOnce(&str) -> Loaded,
    ) -> Option<UiAction> {
        let lightbox = self.features.shell.lightbox.as_ref()?;
        let source = &lightbox.current().url;
        let found = lookup(source);
        let known = lightbox.loaded.get(source);
        (lightbox.viewport != viewport || known != Some(&found)).then(|| {
            ShellAction::LightboxMeasured {
                viewport,
                source: source.clone(),
                natural: found.natural,
                failed: found.failed,
            }
            .into()
        })
    }
}
