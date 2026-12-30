// why: this is the macOS shell; elsewhere it builds only so the workspace does.
#![cfg_attr(
    not(target_os = "macos"),
    allow(dead_code, unused_imports, reason = "only the macOS modules use these")
)]

pub mod a11y;
pub mod clipboard;
pub mod dialogs;
pub mod files;
pub mod hub_token;
pub mod input;
pub mod legacy_keychain;
pub mod macos;
pub mod menu;
pub mod notifications;
pub mod opener;
pub mod perf;
pub mod quick_entry;
pub mod shortcut;
pub mod spelling;
pub mod updater;
pub mod url_policy;
pub mod web;
pub mod window_state;

pub use accesskit_winit::{Event as A11yEvent, WindowEvent as A11yWindowEvent};
pub use a11y::{map_role, A11yCommand, A11yTree, AccessKitBridge};
pub use input::{pointer_in_window, prefers_reduced_motion};
pub use macos::{
    configure_macos_window, focus_macos_application, hide_macos_application,
    layout_macos_traffic_lights, macos_app_is_active, macos_double_click_interval,
    minimize_macos_window, perform_macos_titlebar_double_click, place_quick_entry_window,
    set_macos_dock_icon, sync_macos_window_appearance, toggle_macos_fullscreen,
    swipe_navigation, DockClicks, Swipes,
};

use anyhow::Result;
use roger_core::{CursorKind, KeyCode, Modifiers, ViewMode};
use thiserror::Error;
use winit::dpi::LogicalSize;
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowAttributes, WindowLevel};

#[derive(Debug, Error)]
pub enum ShellError {
    #[error("failed to obtain raw window handle: {0}")]
    WindowHandle(String),
    #[error("expected AppKit raw window handle on macOS")]
    UnsupportedWindowHandle,
    #[error("NSView is not attached to an NSWindow")]
    MissingNsWindow,
    #[error("this works only on the main thread")]
    NotOnMainThread,
    #[error("{0} is not supported here")]
    Unsupported(&'static str),
    #[error("failed to initialize clipboard: {0}")]
    ClipboardInit(String),
    #[error("failed to read clipboard text: {0}")]
    ClipboardRead(String),
    #[error("failed to write clipboard text: {0}")]
    ClipboardWrite(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowRole {
    Main,
    QuickEntry,
}

impl From<ViewMode> for WindowRole {
    fn from(mode: ViewMode) -> Self {
        match mode {
            ViewMode::Main => Self::Main,
            ViewMode::QuickEntry => Self::QuickEntry,
        }
    }
}

impl From<WindowRole> for ViewMode {
    fn from(role: WindowRole) -> Self {
        match role {
            WindowRole::Main => Self::Main,
            WindowRole::QuickEntry => Self::QuickEntry,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowConfig {
    pub role: WindowRole,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub dark_mode: bool,
}

impl WindowConfig {
    pub fn main_default(dark_mode: bool) -> Self {
        Self {
            role: WindowRole::Main,
            title: "Roger".to_string(),
            width: 1280,
            height: 820,
            min_width: 780,
            min_height: 540,
            dark_mode,
        }
    }

    pub fn quick_entry_default(dark_mode: bool) -> Self {
        Self {
            role: WindowRole::QuickEntry,
            title: "Roger Quick Entry".to_string(),
            width: 600,
            height: 172,
            min_width: 520,
            min_height: 150,
            dark_mode,
        }
    }

    pub fn for_mode(mode: ViewMode, dark_mode: bool) -> Self {
        match mode {
            ViewMode::Main => Self::main_default(dark_mode),
            ViewMode::QuickEntry => Self::quick_entry_default(dark_mode),
        }
    }
}

pub fn window_attributes(config: &WindowConfig) -> WindowAttributes {
    let mut attrs = Window::default_attributes()
        .with_title(config.title.clone())
        .with_inner_size(LogicalSize::new(config.width, config.height))
        .with_min_inner_size(LogicalSize::new(config.min_width, config.min_height));

    if config.role == WindowRole::QuickEntry {
        attrs = attrs
            .with_decorations(false)
            .with_transparent(true)
            .with_window_level(WindowLevel::AlwaysOnTop);
    }

    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::WindowAttributesExtMacOS;

        if config.role == WindowRole::Main {
            attrs = attrs
                .with_titlebar_transparent(true)
                .with_fullsize_content_view(true)
                .with_title_hidden(true);
        }
    }

    attrs
}

#[derive(Default)]
pub struct ClipboardBridge {
    inner: Option<arboard::Clipboard>,
}

impl ClipboardBridge {
    pub fn new() -> Result<Self> {
        let clipboard = arboard::Clipboard::new()
            .map_err(|e| ShellError::ClipboardInit(e.to_string()))?;
        Ok(Self {
            inner: Some(clipboard),
        })
    }

    pub fn lazy() -> Self {
        Self { inner: None }
    }

    fn ensure(&mut self) -> Result<&mut arboard::Clipboard> {
        if self.inner.is_none() {
            let clipboard = arboard::Clipboard::new()
                .map_err(|e| ShellError::ClipboardInit(e.to_string()))?;
            self.inner = Some(clipboard);
        }
        self.inner
            .as_mut()
            .ok_or_else(|| ShellError::ClipboardInit("clipboard unavailable".into()).into())
    }

    pub fn get_text(&mut self) -> Result<String> {
        self.ensure()?
            .get_text()
            .map_err(|e| ShellError::ClipboardRead(e.to_string()).into())
    }

    pub fn set_text(&mut self, text: &str) -> Result<()> {
        self.ensure()?
            .set_text(text.to_string())
            .map_err(|e| ShellError::ClipboardWrite(e.to_string()).into())
    }
}

pub fn map_modifiers(mods: ModifiersState) -> Modifiers {
    Modifiers {
        shift: mods.shift_key(),
        ctrl: mods.control_key(),
        alt: mods.alt_key(),
        cmd: mods.super_key(),
    }
}

pub fn map_winit_key(key: &Key, mods: ModifiersState) -> (Option<KeyCode>, Modifiers) {
    let modifiers = map_modifiers(mods);

    let code = match key {
        Key::Named(named) => match named {
            NamedKey::Enter => Some(KeyCode::Enter),
            NamedKey::Escape => Some(KeyCode::Escape),
            NamedKey::Backspace => Some(KeyCode::Backspace),
            NamedKey::Delete => Some(KeyCode::Delete),
            NamedKey::Tab => Some(KeyCode::Tab),
            NamedKey::ArrowLeft => Some(KeyCode::Left),
            NamedKey::ArrowRight => Some(KeyCode::Right),
            NamedKey::ArrowUp => Some(KeyCode::Up),
            NamedKey::ArrowDown => Some(KeyCode::Down),
            NamedKey::Home => Some(KeyCode::Home),
            NamedKey::End => Some(KeyCode::End),
            NamedKey::PageUp => Some(KeyCode::PageUp),
            NamedKey::PageDown => Some(KeyCode::PageDown),
            NamedKey::Space => Some(KeyCode::Char(' ')),
            _ => None,
        },
        Key::Character(s) => {
            let mut chars = s.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => Some(KeyCode::Char(ch)),
                _ => None,
            }
        }
        _ => None,
    };

    (code, modifiers)
}

pub fn map_cursor(cursor: CursorKind) -> CursorIcon {
    match cursor {
        CursorKind::Default => CursorIcon::Default,
        CursorKind::Pointer => CursorIcon::Pointer,
        CursorKind::Text => CursorIcon::Text,
        CursorKind::Grab => CursorIcon::Grab,
    }
}
