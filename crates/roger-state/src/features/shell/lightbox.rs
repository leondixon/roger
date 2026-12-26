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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BackendEffect;
    use roger_core::NativeAction;

    fn image(name: &str) -> Attachment {
        Attachment {
            id: name.into(),
            original_name: format!("{name}.png"),
            url: format!("/api/attachments/{name}.png"),
            is_image: true,
            ..Default::default()
        }
    }

    fn open(names: &[&str], index: usize) -> AppState {
        let mut state = AppState::default();
        let images = names.iter().map(|name| image(name)).collect();
        state.apply_action(ShellAction::OpenLightbox { images, index }.into());
        state
    }

    fn lightbox(state: &AppState) -> &Lightbox {
        state.features.shell.lightbox.as_ref().expect("open")
    }

    fn measure(state: &mut AppState, width: f32, height: f32) {
        let natural = Loaded {
            natural: Some(Size::new(width, height)),
            failed: false,
        };
        let action = state
            .lightbox_measurement(Size::new(1000.0, 1000.0), |_| natural)
            .expect("something to report");
        state.apply_action(action);
    }

    fn drag(state: &mut AppState, phase: DragPhase, dx: i32, dy: i32) {
        state.apply_action(UiAction::Drag(DragEvent {
            id: LIGHTBOX_IMAGE.into(),
            phase,
            x: 0,
            y: 0,
            dx,
            dy,
        }));
    }

    #[test]
    fn opening_without_images_shows_nothing() {
        assert!(open(&[], 0).features.shell.lightbox.is_none());
    }

    #[test]
    fn an_index_past_the_end_opens_the_last_image() {
        assert_eq!(lightbox(&open(&["a", "b"], 9)).current().id, "b");
    }

    #[test]
    fn stepping_wraps_around_and_fits_the_new_image() {
        let mut state = open(&["a", "b"], 0);
        state.apply_action(ShellAction::LightboxZoomBy(0.5).into());
        state.apply_action(ShellAction::LightboxStep(-1).into());
        assert_eq!(lightbox(&state).current().id, "b");
        assert_eq!(lightbox(&state).zoom(), 1.0);
        state.apply_action(ShellAction::LightboxStep(1).into());
        assert_eq!(lightbox(&state).current().id, "a");
    }

    #[test]
    fn zoom_stays_between_half_and_whichever_is_larger_of_three_and_actual_size() {
        let mut state = open(&["a"], 0);
        measure(&mut state, 4100.0, 1000.0);
        assert_eq!(lightbox(&state).percent(), 20);
        state.apply_action(ShellAction::LightboxZoomScale(100.0).into());
        assert_eq!(lightbox(&state).percent(), 100);
        assert!(!lightbox(&state).can_zoom_in());
        state.apply_action(ShellAction::LightboxZoomScale(0.001).into());
        assert_eq!(lightbox(&state).zoom(), MIN_ZOOM);
        assert!(!lightbox(&state).can_zoom_out());
    }

    #[test]
    fn actual_size_switches_between_one_to_one_and_fit() {
        let mut state = open(&["a"], 0);
        measure(&mut state, 1640.0, 800.0);
        state.apply_action(ShellAction::LightboxActualSize.into());
        assert!(lightbox(&state).is_actual_size());
        assert_eq!(lightbox(&state).percent(), 100);
        state.apply_action(ShellAction::LightboxActualSize.into());
        assert_eq!(lightbox(&state).zoom(), 1.0);
        assert_eq!(lightbox(&state).percent(), 50);
    }

    #[test]
    fn actual_size_waits_for_the_image_size() {
        let mut state = open(&["a"], 0);
        state.apply_action(ShellAction::LightboxActualSize.into());
        assert_eq!(lightbox(&state).zoom(), 1.0);
        assert!(!lightbox(&state).is_actual_size());
    }

    #[test]
    fn dragging_pans_no_further_than_the_image_reaches() {
        let mut state = open(&["a"], 0);
        measure(&mut state, 1640.0, 800.0);
        state.apply_action(ShellAction::LightboxActualSize.into());
        drag(&mut state, DragPhase::Start, 0, 0);
        drag(&mut state, DragPhase::Move, -100, 50);
        assert_eq!(lightbox(&state).pan(), (-100.0, 20.0));
        drag(&mut state, DragPhase::End, -5000, 0);
        assert_eq!(lightbox(&state).pan(), (-400.0, 0.0));
        state.apply_action(ShellAction::LightboxFit.into());
        assert_eq!(lightbox(&state).pan(), (0.0, 0.0));
    }

    #[test]
    fn a_cancelled_drag_puts_the_image_back() {
        let mut state = open(&["a"], 0);
        measure(&mut state, 1640.0, 800.0);
        state.apply_action(ShellAction::LightboxActualSize.into());
        drag(&mut state, DragPhase::Start, 0, 0);
        drag(&mut state, DragPhase::Move, -100, 0);
        drag(&mut state, DragPhase::Cancel, -100, 0);
        assert_eq!(lightbox(&state).pan(), (0.0, 0.0));
    }

    #[test]
    fn nothing_is_reported_twice() {
        let mut state = open(&["a"], 0);
        measure(&mut state, 100.0, 100.0);
        let same = Loaded {
            natural: Some(Size::new(100.0, 100.0)),
            failed: false,
        };
        let viewport = Size::new(1000.0, 1000.0);
        assert!(state.lightbox_measurement(viewport, |_| same).is_none());
        state.apply_action(ShellAction::CloseLightbox.into());
        assert!(state.lightbox_measurement(viewport, |_| same).is_none());
    }

    #[test]
    fn a_saved_file_is_named_and_can_be_revealed() {
        let mut state = AppState::default();
        state.apply_native_event(roger_core::NativeEvent::Saved {
            path: "/Users/x/Downloads/shot.png".into(),
        });
        let toast = state.features.shell.toasts.last().expect("toast").clone();
        assert_eq!(toast.message, "Saved shot.png");
        assert_eq!(
            toast.action.as_ref().expect("action").label,
            "Show in Finder"
        );
        let effect = state.apply_action(ShellAction::RunToastAction(toast.id).into());
        assert!(matches!(
            effect,
            Some(BackendEffect::Native(NativeAction::RevealInFinder(path)))
                if path == "/Users/x/Downloads/shot.png"
        ));
    }

    #[test]
    fn wheel_zoom_keeps_the_point_under_the_pointer_and_adds_up_small_steps() {
        let mut state = open(&["a"], 0);
        measure(&mut state, 4000.0, 3000.0);
        let wheel = |factor, x, y| roger_core::UiAction::WheelZoom {
            factor,
            from_center: Point::new(x, y),
        };
        for _ in 0..3 {
            state.apply_action(wheel(1.001, 0.0, 0.0));
        }
        assert!(lightbox(&state).zoom() > 1.002);

        let before = lightbox(&state).zoom();
        state.apply_action(wheel(2.0 / before, 100.0, 50.0));
        let ratio = 2.0 / before;
        let pan = lightbox(&state).pan();
        assert!((pan.0 - 100.0 * (1.0 - ratio)).abs() < 0.01, "{pan:?}");
        assert!((pan.1 - 50.0 * (1.0 - ratio)).abs() < 0.01, "{pan:?}");
    }
}
