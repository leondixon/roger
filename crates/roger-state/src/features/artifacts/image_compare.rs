use crate::AppState;
use roger_core::{DragEvent, DragPhase, ImageCompareAction, ImageCompareMode};
use serde::{Deserialize, Serialize};

pub const IMAGE_COMPARE_SLIDER: &str = "image-compare-slider";
const MIN_SPLIT: f32 = 0.05;
const MAX_SPLIT: f32 = 0.95;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageCompareState {
    pub before_id: String,
    pub after_id: String,
    pub mode: ImageCompareMode,
    pub split: f32,
}

impl Default for ImageCompareState {
    fn default() -> Self {
        Self {
            before_id: String::new(),
            after_id: String::new(),
            mode: ImageCompareMode::SideBySide,
            split: 0.5,
        }
    }
}

impl ImageCompareState {
    pub fn matches_pair(&self, before_id: &str, after_id: &str) -> bool {
        self.before_id == before_id && self.after_id == after_id
    }

    pub fn involves(&self, artifact_id: &str) -> bool {
        self.before_id == artifact_id || self.after_id == artifact_id
    }
}

impl AppState {
    pub(crate) fn apply_image_compare(&mut self, action: ImageCompareAction) {
        let slot = &mut self.features.artifacts.image_compare;
        match action {
            ImageCompareAction::Toggle {
                before_id,
                after_id,
            } => {
                let same = slot
                    .as_ref()
                    .is_some_and(|s| s.matches_pair(&before_id, &after_id));
                if same {
                    *slot = None;
                } else {
                    *slot = Some(ImageCompareState {
                        before_id,
                        after_id,
                        mode: ImageCompareMode::SideBySide,
                        split: 0.5,
                    });
                }
            }
            ImageCompareAction::SetMode(mode) => {
                if let Some(compare) = slot.as_mut() {
                    compare.mode = mode;
                }
            }
            ImageCompareAction::SetSplit(split) => {
                if let Some(compare) = slot.as_mut() {
                    compare.split = split.clamp(MIN_SPLIT, MAX_SPLIT);
                }
            }
            ImageCompareAction::Close => {
                *slot = None;
            }
        }
    }

    pub(crate) fn drag_image_compare_slider(&mut self, event: &DragEvent) {
        if event.phase != DragPhase::Move {
            return;
        }
        let rail = if self.features.artifacts.rail {
            284.0
        } else {
            0.0
        };
        let stage_width = (self.viewport_width() - rail - 96.0).max(320.0);
        let Some(compare) = self.features.artifacts.image_compare.as_mut() else {
            return;
        };
        compare.split = (compare.split + event.dx as f32 / stage_width).clamp(MIN_SPLIT, MAX_SPLIT);
    }

    fn viewport_width(&self) -> f32 {
        960.0
    }
}
