//! `window-state.json`: where the main window was, in the format the Electron app uses.

use anyhow::{Context, Result};
use roger_core::Rect;
use serde::{Deserialize, Serialize};
use std::path::Path;

const DEFAULT_WIDTH: f64 = 1280.0;
const DEFAULT_HEIGHT: f64 = 820.0;
const MIN_WIDTH: f64 = 780.0;
const MIN_HEIGHT: f64 = 540.0;
const MIN_VISIBLE: f64 = 50.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowState {
    pub width: f64,
    pub height: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default)]
    pub is_maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            width: DEFAULT_WIDTH,
            height: DEFAULT_HEIGHT,
            x: None,
            y: None,
            is_maximized: false,
        }
    }
}

impl WindowState {
    /// A missing or broken file gives the defaults, because a window must open either way.
    pub fn load(user_data_dir: &Path, displays: &[Rect]) -> Self {
        std::fs::read_to_string(user_data_dir.join("window-state.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .map(|state| state.sanitized(displays))
            .unwrap_or_default()
    }

    pub fn save(&self, user_data_dir: &Path) -> Result<()> {
        std::fs::create_dir_all(user_data_dir)
            .with_context(|| format!("failed to create {}", user_data_dir.display()))?;
        let path = user_data_dir.join("window-state.json");
        std::fs::write(&path, serde_json::to_string_pretty(self)?)
            .with_context(|| format!("failed to write {}", path.display()))
    }

    fn sanitized(self, displays: &[Rect]) -> Self {
        let size = |value: f64, min: f64, default: f64| {
            if value.is_finite() && value >= min {
                value.round()
            } else {
                default
            }
        };
        let width = size(self.width, MIN_WIDTH, DEFAULT_WIDTH);
        let height = size(self.height, MIN_HEIGHT, DEFAULT_HEIGHT);
        let position = self.x.zip(self.y).filter(|(x, y)| {
            displays.iter().any(|area| {
                *x < f64::from(area.right()) - MIN_VISIBLE
                    && x + width > f64::from(area.x) + MIN_VISIBLE
                    && *y < f64::from(area.bottom()) - MIN_VISIBLE
                    && y + height > f64::from(area.y) + MIN_VISIBLE
            })
        });
        Self {
            width,
            height,
            x: position.map(|(x, _)| x.round()),
            y: position.map(|(_, y)| y.round()),
            is_maximized: self.is_maximized,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DISPLAY: Rect = Rect::new(0.0, 25.0, 1440.0, 875.0);

    fn state(width: f64, x: f64) -> WindowState {
        WindowState {
            width,
            height: 800.0,
            x: Some(x),
            y: Some(40.0),
            is_maximized: false,
        }
    }

    #[test]
    fn a_window_off_every_display_loses_only_its_position() {
        assert_eq!(state(1000.0, 100.0).sanitized(&[DISPLAY]).x, Some(100.0));
        let lost = state(1000.0, 1400.0).sanitized(&[DISPLAY]);
        assert_eq!((lost.x, lost.y, lost.width), (None, None, 1000.0));
        assert_eq!(
            state(10.0, 100.0).sanitized(&[DISPLAY]).width,
            DEFAULT_WIDTH
        );
    }

    #[test]
    fn reads_and_writes_the_electron_file() {
        let dir = std::env::temp_dir().join(format!("roger-ws-{}", std::process::id()));
        assert_eq!(WindowState::load(&dir, &[DISPLAY]), WindowState::default());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("window-state.json"),
            r#"{ "width": 1200, "height": 800, "x": 10, "y": 40, "isMaximized": true }"#,
        )
        .unwrap();
        let loaded = WindowState::load(&dir, &[DISPLAY]);
        assert_eq!((loaded.width, loaded.x), (1200.0, Some(10.0)));
        assert!(loaded.is_maximized);
        loaded.save(&dir).unwrap();
        assert_eq!(WindowState::load(&dir, &[DISPLAY]), loaded);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
