//! The quick-entry window: its settings file, its shortcut, and when it shows, hides and closes.

use crate::shortcut::{Accelerator, GlobalShortcut};
use anyhow::{bail, Context, Result};
use roger_core::{QuickEntryStatus, Rect, Size};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const QUICK_ENTRY_SIZE: Size = Size::new(600.0, 172.0);
const MAX_TEXT_CHARS: usize = 100_000;
const DEFAULT_SHORTCUT: &str = "CommandOrControl+Shift+Space";
const MAX_SHORTCUT_LENGTH: usize = 100;
const IDLE_CLOSE_AFTER: Duration = Duration::from_secs(5 * 60);

/// The contents of `quick-entry-config.json`, which the Electron app reads and writes too.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickEntryConfig {
    pub enabled: bool,
    pub shortcut: String,
}

impl Default for QuickEntryConfig {
    fn default() -> Self {
        Self {
            enabled: cfg!(target_os = "macos"),
            shortcut: DEFAULT_SHORTCUT.to_string(),
        }
    }
}

impl QuickEntryConfig {
    fn load(path: &Path) -> Result<Self> {
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => {
                return Err(error).with_context(|| format!("failed to read {}", path.display()));
            }
        };
        let defaults = Self::default();
        let parsed: serde_json::Value = match serde_json::from_str(&raw) {
            Ok(parsed) => parsed,
            Err(error) => {
                tracing::warn!("ignoring malformed {}: {error}", path.display());
                return Ok(defaults);
            }
        };
        Ok(Self {
            enabled: parsed["enabled"].as_bool().unwrap_or(defaults.enabled),
            shortcut: parsed["shortcut"]
                .as_str()
                .and_then(normalize_shortcut)
                .unwrap_or(defaults.shortcut),
        })
    }

    fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)
            .with_context(|| format!("failed to write {}", path.display()))
    }
}

fn normalize_shortcut(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty() && trimmed.len() <= MAX_SHORTCUT_LENGTH).then(|| trimmed.to_string())
}

/// Owns the settings file and the registered shortcut.
pub struct QuickEntryShortcut {
    path: PathBuf,
    config: QuickEntryConfig,
    registered: Option<GlobalShortcut>,
    error: Option<String>,
    on_press: std::rc::Rc<dyn Fn()>,
}

impl QuickEntryShortcut {
    pub fn load(user_data_dir: &Path, on_press: impl Fn() + 'static) -> Result<Self> {
        let path = user_data_dir.join("quick-entry-config.json");
        let mut this = Self {
            config: QuickEntryConfig::load(&path)?,
            path,
            registered: None,
            error: None,
            on_press: std::rc::Rc::new(on_press),
        };
        this.apply();
        Ok(this)
    }

    pub fn update(&mut self, enabled: Option<bool>, shortcut: Option<&str>) -> Result<()> {
        let mut next = self.config.clone();
        if let Some(enabled) = enabled {
            next.enabled = enabled;
        }
        if let Some(shortcut) = shortcut {
            let Some(shortcut) = normalize_shortcut(shortcut) else {
                bail!("the quick-entry shortcut must be 1 to {MAX_SHORTCUT_LENGTH} characters");
            };
            next.shortcut = shortcut;
        }
        next.save(&self.path)?;
        self.config = next;
        self.apply();
        Ok(())
    }

    pub fn status(&self) -> QuickEntryStatus {
        QuickEntryStatus {
            enabled: self.config.enabled,
            shortcut: self.config.shortcut.clone(),
            registered: self.registered.is_some(),
            error: self.error.clone(),
            platform: node_platform().to_string(),
        }
    }

    // why: a shortcut that cannot be registered is shown in Settings, where the user can change it.
    fn apply(&mut self) {
        self.registered = None;
        self.error = None;
        if !self.config.enabled {
            return;
        }
        let shortcut = &self.config.shortcut;
        let accelerator = match Accelerator::parse(shortcut) {
            Ok(accelerator) => accelerator,
            Err(error) => {
                self.error = Some(format!("Invalid shortcut \"{shortcut}\": {error}"));
                return;
            }
        };
        let on_press = std::rc::Rc::clone(&self.on_press);
        match GlobalShortcut::register(&accelerator, move || on_press()) {
            Ok(registered) => self.registered = Some(registered),
            Err(error) => {
                tracing::warn!("quick-entry shortcut {shortcut:?}: {error:#}");
                self.error = Some(format!(
                    "Shortcut \"{shortcut}\" is unavailable (in use by another app or unsupported \
                     on this system)."
                ));
            }
        }
    }
}

fn node_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        other => other,
    }
}

pub fn validate_quick_entry_text(text: &str) -> Result<&str> {
    let text = text.trim();
    if text.is_empty() {
        bail!("quick entry needs some text");
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        bail!("quick entry text exceeds {MAX_TEXT_CHARS} characters");
    }
    Ok(text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hide {
    /// Give the keyboard back to the app that was in front before the window appeared.
    pub hide_app: bool,
}

/// Decides when the window is on screen. It does no work itself.
#[derive(Debug, Default)]
pub struct QuickEntryVisibility {
    is_visible: bool,
    has_had_focus: bool,
    is_menu_open: bool,
    returns_to_roger: bool,
    hidden_at: Option<Instant>,
}

impl QuickEntryVisibility {
    pub fn is_visible(&self) -> bool {
        self.is_visible
    }

    pub fn show(&mut self, is_roger_focused: bool) {
        if self.is_visible {
            return;
        }
        self.is_visible = true;
        self.has_had_focus = false;
        self.returns_to_roger = is_roger_focused;
        self.hidden_at = None;
    }

    pub fn hide(&mut self, restore_focus: bool, now: Instant) -> Option<Hide> {
        if !self.is_visible {
            return None;
        }
        self.is_visible = false;
        self.hidden_at = Some(now);
        Some(Hide {
            hide_app: restore_focus && !self.returns_to_roger,
        })
    }

    pub fn focus(&mut self) {
        self.has_had_focus = true;
    }

    /// The focus has already moved elsewhere, so nothing has to give it back.
    pub fn blur(&mut self, now: Instant) -> Option<Hide> {
        // why: a new window reports that it has no focus before it first gets it.
        if self.is_menu_open || !self.has_had_focus {
            return None;
        }
        self.hide(false, now)
    }

    pub fn set_menu_open(&mut self, is_open: bool) {
        self.is_menu_open = is_open;
    }

    pub fn idle_deadline(&self) -> Option<Instant> {
        self.hidden_at.map(|at| at + IDLE_CLOSE_AFTER)
    }

    /// A hidden window that still holds text is kept, so that the text is there next time.
    pub fn should_close(&mut self, now: Instant, is_empty: bool) -> bool {
        if self.is_menu_open || self.idle_deadline().is_none_or(|deadline| now < deadline) {
            return false;
        }
        self.hidden_at = None;
        is_empty
    }
}

/// Where the window goes on a display, measured from the display's top left corner.
// why: the upper third, like Spotlight, keeps it off the middle of what the user is doing.
pub fn quick_entry_frame(work_area: Rect) -> Rect {
    Rect::new(
        (work_area.x + (work_area.width - QUICK_ENTRY_SIZE.width) / 2.0).round(),
        (work_area.y + work_area.height * 0.28 - QUICK_ENTRY_SIZE.height / 2.0).round(),
        QUICK_ENTRY_SIZE.width,
        QUICK_ENTRY_SIZE.height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-qe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_file_matches_the_one_electron_writes() {
        let path = temp_dir("format").join("quick-entry-config.json");
        assert_eq!(
            QuickEntryConfig::load(&path).unwrap(),
            QuickEntryConfig::default()
        );
        let config = QuickEntryConfig {
            enabled: false,
            shortcut: "Alt+Space".into(),
        };
        config.save(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{\n  \"enabled\": false,\n  \"shortcut\": \"Alt+Space\"\n}"
        );
        assert_eq!(QuickEntryConfig::load(&path).unwrap(), config);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn broken_or_partial_files_fall_back_field_by_field() {
        let dir = temp_dir("broken");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("quick-entry-config.json");
        let load = |raw: &str| {
            std::fs::write(&path, raw).unwrap();
            QuickEntryConfig::load(&path).unwrap()
        };
        assert_eq!(load("{nope"), QuickEntryConfig::default());
        assert_eq!(load("[]"), QuickEntryConfig::default());
        let partial = load(r#"{"enabled": false, "shortcut": "  "}"#);
        assert!(!partial.enabled);
        assert_eq!(partial.shortcut, DEFAULT_SHORTCUT);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_bad_shortcut_is_saved_and_reported_rather_than_fatal() {
        let dir = temp_dir("bad");
        QuickEntryConfig {
            enabled: true,
            shortcut: "Cmd+Banana".into(),
        }
        .save(&dir.join("quick-entry-config.json"))
        .unwrap();
        let mut shortcut = QuickEntryShortcut::load(&dir, || {}).unwrap();
        let status = shortcut.status();
        assert!(!status.registered);
        assert!(status
            .error
            .unwrap()
            .contains("Invalid shortcut \"Cmd+Banana\""));

        assert!(shortcut.update(None, Some("  ")).is_err());
        shortcut.update(Some(false), None).unwrap();
        assert_eq!(shortcut.status().error, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn focus_returns_to_the_previous_app_only_when_it_was_not_roger() {
        let now = Instant::now();
        let mut window = QuickEntryVisibility::default();
        window.show(false);
        assert_eq!(window.hide(true, now), Some(Hide { hide_app: true }));
        window.show(true);
        assert_eq!(window.hide(true, now), Some(Hide { hide_app: false }));
        window.show(false);
        assert_eq!(window.blur(now), None);
        window.focus();
        assert_eq!(window.blur(now), Some(Hide { hide_app: false }));
        assert_eq!(window.blur(now), None);
    }

    #[test]
    fn an_open_menu_keeps_the_window_up() {
        let now = Instant::now();
        let mut window = QuickEntryVisibility::default();
        window.show(false);
        window.focus();
        window.set_menu_open(true);
        assert_eq!(window.blur(now), None);
        assert!(window.is_visible());
        window.set_menu_open(false);
        assert!(window.blur(now).is_some());
    }

    #[test]
    fn an_idle_window_closes_after_five_minutes_unless_it_holds_text() {
        let now = Instant::now();
        let later = now + IDLE_CLOSE_AFTER;
        let mut window = QuickEntryVisibility::default();
        assert!(!window.should_close(later, true));
        window.show(false);
        window.hide(true, now);
        assert!(!window.should_close(later - Duration::from_secs(1), true));
        assert!(window.should_close(later, true));

        window.show(false);
        window.hide(true, now);
        assert!(!window.should_close(later, false));

        window.show(false);
        window.hide(true, now);
        window.show(false);
        assert!(!window.should_close(later, true));
    }

    #[test]
    fn the_window_sits_in_the_upper_third_of_its_display() {
        let frame = quick_entry_frame(Rect::new(1440.0, 25.0, 1000.0, 1000.0));
        assert_eq!(frame, Rect::new(1640.0, 219.0, 600.0, 172.0));
    }
}
