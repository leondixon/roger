pub mod a11y;
pub mod clipboard;
pub mod dialogs;
pub mod files;
pub mod input;
pub mod keychain;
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
    layout_macos_traffic_lights, macos_double_click_interval, minimize_macos_window,
    perform_macos_titlebar_double_click, place_quick_entry_window,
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

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit::{NodeId as AkNodeId, Rect as AkRect, Role as AkRole, Toggled};
    use roger_core::{
        ApproxTextMeasurer, FrameOutput, NodeId, Rect, Role, SemanticNode, UiTree,
    };

    #[test]
    fn window_config_defaults_match_spec() {
        let main_dark = WindowConfig::main_default(true);
        assert_eq!(main_dark.role, WindowRole::Main);
        assert_eq!(main_dark.title, "Roger");
        assert_eq!(main_dark.width, 1280);
        assert_eq!(main_dark.height, 820);
        assert_eq!(main_dark.min_width, 780);
        assert_eq!(main_dark.min_height, 540);
        assert!(main_dark.dark_mode);

        let quick_light = WindowConfig::quick_entry_default(false);
        assert_eq!(quick_light.role, WindowRole::QuickEntry);
        assert_eq!(quick_light.title, "Roger Quick Entry");
        assert_eq!(quick_light.width, 600);
        assert_eq!(quick_light.height, 172);
        assert_eq!(quick_light.min_width, 520);
        assert_eq!(quick_light.min_height, 150);
        assert!(!quick_light.dark_mode);

        let main_attrs = window_attributes(&main_dark);
        assert_eq!(main_attrs.title, "Roger");
        assert!(main_attrs.decorations);

        let quick_attrs = window_attributes(&quick_light);
        assert_eq!(quick_attrs.title, "Roger Quick Entry");
        assert!(!quick_attrs.decorations);
        assert!(quick_attrs.transparent);
        assert_eq!(quick_attrs.window_level, WindowLevel::AlwaysOnTop);
    }

    #[test]
    fn accesskit_tree_update_preserves_structure_and_properties() {
        let ui_tree = UiTree {
            root: NodeId(1),
            nodes: vec![
                SemanticNode {
                    id: NodeId(1),
                    test_id: Some("root".into()),
                    role: Role::Window,
                    label: "Roger".into(),
                    value: None,
                    bounds: Rect::new(0.0, 0.0, 1280.0, 820.0),
                    focused: false,
                    selected: false,
                    disabled: false,
                    checked: None,
                    children: vec![NodeId(2), NodeId(3), NodeId(4)],
                },
                SemanticNode {
                    id: NodeId(2),
                    test_id: Some("composer".into()),
                    role: Role::TextBox,
                    label: "Message".into(),
                    value: Some("hello".into()),
                    bounds: Rect::new(20.0, 740.0, 600.0, 44.0),
                    focused: true,
                    selected: false,
                    disabled: false,
                    checked: None,
                    children: vec![],
                },
                SemanticNode {
                    id: NodeId(3),
                    test_id: Some("auto-switch".into()),
                    role: Role::Switch,
                    label: "Autonomous".into(),
                    value: None,
                    bounds: Rect::new(20.0, 12.0, 96.0, 28.0),
                    focused: false,
                    selected: false,
                    disabled: false,
                    checked: Some(true),
                    children: vec![],
                },
                SemanticNode {
                    id: NodeId(4),
                    test_id: Some("tab-active".into()),
                    role: Role::Tab,
                    label: "Active".into(),
                    value: None,
                    bounds: Rect::new(140.0, 12.0, 80.0, 28.0),
                    focused: false,
                    selected: true,
                    disabled: true,
                    checked: Some(false),
                    children: vec![],
                },
            ],
        };

        let frame = FrameOutput {
            ui_tree,
            ..FrameOutput::default()
        };
        let update = A11yTree::build(&frame, 2.0, &ApproxTextMeasurer).update;
        let ids: Vec<AkNodeId> = update.nodes.iter().map(|(id, _)| *id).collect();
        assert_eq!(update.tree.as_ref().map(|t| t.root), Some(ids[0]));
        assert_eq!(update.focus, ids[1]);
        assert_eq!(update.nodes.len(), 4);

        let root = &update.nodes[0];
        assert_eq!(root.1.role(), AkRole::Window);
        assert_eq!(root.1.label(), Some("Roger"));
        assert_eq!(
            root.1.bounds(),
            Some(AkRect::new(0.0, 0.0, 1280.0, 820.0))
        );
        assert_eq!(root.1.children(), &ids[1..]);

        let composer = &update.nodes[1];
        assert_eq!(composer.1.role(), AkRole::TextInput);
        assert_eq!(composer.1.label(), Some("Message"));
        assert_eq!(composer.1.value(), Some("hello"));
        assert_eq!(
            composer.1.bounds(),
            Some(AkRect::new(20.0, 740.0, 620.0, 784.0))
        );

        let switch_node = &update.nodes[2];
        assert_eq!(switch_node.1.role(), AkRole::Switch);
        assert_eq!(switch_node.1.toggled(), Some(Toggled::True));
        assert!(!switch_node.1.is_disabled());

        let tab_node = &update.nodes[3];
        assert_eq!(tab_node.1.role(), AkRole::Tab);
        assert_eq!(tab_node.1.is_selected(), Some(true));
        assert!(tab_node.1.is_disabled());
        assert_eq!(tab_node.1.toggled(), Some(Toggled::False));
    }

    #[test]
    fn accesskit_maps_all_roles() {
        let cases = [
            (Role::Window, AkRole::Window),
            (Role::Region, AkRole::Region),
            (Role::Heading, AkRole::Heading),
            (Role::Text, AkRole::Label),
            (Role::Button, AkRole::Button),
            (Role::TabList, AkRole::TabList),
            (Role::Tab, AkRole::Tab),
            (Role::TabPanel, AkRole::TabPanel),
            (Role::List, AkRole::List),
            (Role::ListItem, AkRole::ListItem),
            (Role::TextBox, AkRole::TextInput),
            (Role::Switch, AkRole::Switch),
            (Role::Badge, AkRole::Status),
            (Role::Dialog, AkRole::Dialog),
            (Role::Canvas, AkRole::Canvas),
            (Role::Separator, AkRole::Splitter),
            (Role::CodeBlock, AkRole::Code),
            (Role::Alert, AkRole::Alert),
            (Role::Menu, AkRole::Menu),
            (Role::MenuItem, AkRole::MenuItem),
            (Role::Tooltip, AkRole::Tooltip),
        ];

        for (role, expected) in cases {
            assert_eq!(a11y::map_role(role), expected);
        }
    }

    #[test]
    fn maps_winit_keys_modifiers_and_cursors() {
        let mods = ModifiersState::SHIFT | ModifiersState::SUPER;
        let (code, mapped_mods) = map_winit_key(&Key::Named(NamedKey::Enter), mods);
        assert_eq!(code, Some(KeyCode::Enter));
        assert!(mapped_mods.shift);
        assert!(mapped_mods.cmd);
        assert!(!mapped_mods.ctrl);
        assert!(!mapped_mods.alt);

        let (code, mapped_mods) = map_winit_key(
            &Key::Character("k".into()),
            ModifiersState::CONTROL | ModifiersState::ALT,
        );
        assert_eq!(code, Some(KeyCode::Char('k')));
        assert!(mapped_mods.ctrl);
        assert!(mapped_mods.alt);
        assert!(!mapped_mods.cmd);

        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::Escape), ModifiersState::empty()).0,
            Some(KeyCode::Escape)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::Backspace), ModifiersState::empty()).0,
            Some(KeyCode::Backspace)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::Delete), ModifiersState::empty()).0,
            Some(KeyCode::Delete)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::PageDown), ModifiersState::empty()).0,
            Some(KeyCode::PageDown)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::Tab), ModifiersState::empty()).0,
            Some(KeyCode::Tab)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::ArrowLeft), ModifiersState::empty()).0,
            Some(KeyCode::Left)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::ArrowRight), ModifiersState::empty()).0,
            Some(KeyCode::Right)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::ArrowUp), ModifiersState::empty()).0,
            Some(KeyCode::Up)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::ArrowDown), ModifiersState::empty()).0,
            Some(KeyCode::Down)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::Home), ModifiersState::empty()).0,
            Some(KeyCode::Home)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::End), ModifiersState::empty()).0,
            Some(KeyCode::End)
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::Space), ModifiersState::empty()).0,
            Some(KeyCode::Char(' '))
        );
        assert_eq!(
            map_winit_key(&Key::Named(NamedKey::F1), ModifiersState::empty()).0,
            None
        );

        assert_eq!(map_cursor(CursorKind::Default), CursorIcon::Default);
        assert_eq!(map_cursor(CursorKind::Pointer), CursorIcon::Pointer);
        assert_eq!(map_cursor(CursorKind::Text), CursorIcon::Text);
    }

    #[test]
    fn accesskit_handles_empty_tree_and_root_focus_fallback() {
        let empty = UiTree {
            root: NodeId(42),
            nodes: vec![],
        };
        let frame = FrameOutput {
            ui_tree: empty,
            ..FrameOutput::default()
        };
        let update = A11yTree::build(&frame, 1.0, &ApproxTextMeasurer).update;
        assert_eq!(update.nodes.len(), 1);
        let (root, node) = &update.nodes[0];
        assert_eq!(update.tree.as_ref().map(|t| t.root), Some(*root));
        assert_eq!(update.focus, *root);
        assert_eq!(node.role(), AkRole::Window);

        assert_eq!(WindowRole::from(ViewMode::Main), WindowRole::Main);
        assert_eq!(WindowRole::from(ViewMode::QuickEntry), WindowRole::QuickEntry);
        assert_eq!(ViewMode::from(WindowRole::Main), ViewMode::Main);
        assert_eq!(ViewMode::from(WindowRole::QuickEntry), ViewMode::QuickEntry);
        assert_eq!(
            WindowConfig::for_mode(ViewMode::QuickEntry, true),
            WindowConfig::quick_entry_default(true)
        );
    }
}
