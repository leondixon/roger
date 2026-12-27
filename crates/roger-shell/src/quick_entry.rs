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

/// why: the Electron app reads and writes this file too.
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
    /// why: hiding the app gives the keyboard back to the one that was in front.
    pub hide_app: bool,
}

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

    /// why: the focus has already moved elsewhere, so nothing has to give it back.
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

    /// why: a hidden window that still holds text is kept, so the text is there next time.
    pub fn should_close(&mut self, now: Instant, is_empty: bool) -> bool {
        if self.is_menu_open || self.idle_deadline().is_none_or(|deadline| now < deadline) {
            return false;
        }
        self.hidden_at = None;
        is_empty
    }
}

// why: the upper third, like Spotlight, keeps it off the middle of what the user is doing.
pub fn quick_entry_frame(work_area: Rect) -> Rect {
    Rect::new(
        (work_area.x + (work_area.width - QUICK_ENTRY_SIZE.width) / 2.0).round(),
        (work_area.y + work_area.height * 0.28 - QUICK_ENTRY_SIZE.height / 2.0).round(),
        QUICK_ENTRY_SIZE.width,
        QUICK_ENTRY_SIZE.height,
    )
}
