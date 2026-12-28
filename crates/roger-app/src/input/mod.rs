//! why: call `sync_ime` after every layout, and use an event yourself only when it was not handled.

use anyhow::{Context, Result};
use roger_core::{
    FrameOutput, ImeEvent, InputEvent, KeyCode, Point, PointerButton, Rect, TextMeasurer, UiAction,
    UiCommand,
};
use roger_kit::editor::EditCommand;
use roger_kit::{Clipboard, Host, Interaction, MemoryClipboard, Response};
use roger_shell::clipboard::{read_paste, Paste};
use roger_shell::files::store_pasted_image;
use roger_shell::{
    map_modifiers, map_winit_key, prefers_reduced_motion, A11yCommand, ClipboardBridge,
};
use roger_state::features::terminal::TerminalRoute;
use roger_state::logic::integrations::clipboard_paste::large_paste;
use roger_state::AppState;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key, ModifiersState};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::Window;

const WHEEL_NOTCH: f32 = 40.0;

struct SystemClipboard {
    text: ClipboardBridge,
    memory: Option<MemoryClipboard>,
    problem: Option<anyhow::Error>,
}

fn store_large_paste(text: &str) -> Result<Vec<String>> {
    let Some(paste) = large_paste(text) else {
        return Ok(Vec::new());
    };
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let dir = std::env::temp_dir().join(format!("roger-paste-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let path = dir.join(paste.file.name);
    std::fs::write(&path, paste.file.bytes)
        .with_context(|| format!("failed to write {}", path.display()))?;
    Ok(vec![path.to_string_lossy().into_owned()])
}

impl Clipboard for SystemClipboard {
    fn read_text(&mut self) -> Option<String> {
        if let Some(memory) = &mut self.memory {
            return memory.read_text();
        }
        self.text.get_text().ok()
    }

    fn read_files(&mut self) -> Vec<String> {
        let paths = if let Some(memory) = &mut self.memory {
            let files = memory.read_files();
            match memory.read_text() {
                Some(text) if files.is_empty() => store_large_paste(&text),
                _ => Ok(files),
            }
        } else {
            read_paste().and_then(|paste| {
                Ok(match paste {
                    Paste::Files(paths) => paths
                        .iter()
                        .map(|path| path.to_string_lossy().into_owned())
                        .collect(),
                    Paste::Image(png) => vec![store_pasted_image(&png)?.path],
                    Paste::Text(text) => store_large_paste(&text)?,
                    Paste::Empty => Vec::new(),
                })
            })
        };
        paths.unwrap_or_else(|error| {
            self.problem = Some(error);
            Vec::new()
        })
    }

    fn write_text(&mut self, text: &str) {
        if let Some(memory) = &mut self.memory {
            return memory.write_text(text);
        }
        if let Err(error) = self.text.set_text(text) {
            self.problem = Some(error);
        }
    }
}

pub struct Input {
    pub ui: Interaction,
    clipboard: SystemClipboard,
    started_at: Instant,
    pointer: Point,
    modifiers: ModifiersState,
    ime_field: Option<String>,
    ime_area: Option<Rect>,
    ime_composing: bool,
    files_over: bool,
    files_dropped: Vec<String>,
}

impl Input {
    pub fn new() -> Self {
        Self {
            ui: Interaction::default(),
            clipboard: SystemClipboard {
                text: ClipboardBridge::lazy(),
                memory: None,
                problem: None,
            },
            started_at: Instant::now(),
            pointer: Point::new(-1.0, -1.0),
            modifiers: ModifiersState::empty(),
            ime_field: None,
            ime_area: None,
            ime_composing: false,
            files_over: false,
            files_dropped: Vec::new(),
        }
    }

    pub fn is_ime_composing(&self) -> bool {
        self.ime_composing || self.ui.is_composing()
    }

    pub fn is_files_over(&self) -> bool {
        self.files_over
    }

    /// why: leaves the clipboard of this computer alone.
    pub fn use_own_clipboard(&mut self) {
        self.clipboard.memory = Some(MemoryClipboard::default());
    }

    pub fn now(&self) -> f64 {
        self.started_at.elapsed().as_secs_f64()
    }

    pub fn instant(&self, at: f64) -> Instant {
        self.started_at + std::time::Duration::from_secs_f64(at.max(0.0))
    }

    pub fn pointer(&self) -> Point {
        self.pointer
    }

    /// why: keeps the pointer over the same spot of the screen when the layout is scaled.
    pub fn rescale_pointer(&mut self, shift: f32) {
        self.pointer = Point::new(self.pointer.x * shift, self.pointer.y * shift);
    }

    pub fn clipboard_text(&mut self) -> Option<String> {
        self.clipboard.read_text()
    }

    pub fn clipboard_files(&mut self) -> Vec<String> {
        self.clipboard.read_files()
    }

    pub fn take_clipboard_problem(&mut self) -> Option<anyhow::Error> {
        self.clipboard.problem.take()
    }

    pub fn copy_text(&mut self, text: &str) -> Result<()> {
        self.clipboard.write_text(text);
        self.clipboard.problem.take().map_or(Ok(()), Err)
    }

    pub fn refresh_preferences(&mut self) {
        self.ui.motion.reduced = prefers_reduced_motion();
    }

    /// why: a key press comes without its text, which [`Self::typed`] returns.
    pub fn translate(&mut self, event: &WindowEvent, scale: f64) -> Option<InputEvent> {
        match event {
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                None
            }
            WindowEvent::Focused(active) => Some(InputEvent::WindowFocus(*active)),
            WindowEvent::CursorMoved { position, .. } => {
                let at = position.to_logical::<f32>(scale);
                self.pointer = Point::new(at.x, at.y);
                Some(InputEvent::PointerMove(self.pointer))
            }
            WindowEvent::CursorLeft { .. } => Some(InputEvent::PointerLeave),
            WindowEvent::MouseInput { state, button, .. } => {
                let pressed = *state == ElementState::Pressed;
                let button = match button {
                    // why: Control-click is the secondary click on macOS.
                    MouseButton::Left if pressed && self.modifiers.control_key() => {
                        PointerButton::Secondary
                    }
                    MouseButton::Left => PointerButton::Primary,
                    MouseButton::Right => PointerButton::Secondary,
                    _ => return None,
                };
                let point = self.pointer;
                Some(if pressed {
                    InputEvent::PointerDown {
                        point,
                        button,
                        modifiers: map_modifiers(self.modifiers),
                    }
                } else {
                    InputEvent::PointerUp { point, button }
                })
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y, precise) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x * WHEEL_NOTCH, y * WHEEL_NOTCH, false),
                    MouseScrollDelta::PixelDelta(p) => {
                        let p = p.to_logical::<f32>(scale);
                        (p.x, p.y, true)
                    }
                };
                Some(InputEvent::Scroll {
                    delta_x: -x,
                    delta_y: -y,
                    precise,
                    modifiers: map_modifiers(self.modifiers),
                })
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let (key, modifiers) = map_winit_key(&self.unaccented(event), self.modifiers);
                // why: a held key must not press the next card's button as well.
                let repeats_a_press = |key: &_| {
                    event.repeat
                        && self.ime_field.is_none()
                        && matches!(key, KeyCode::Enter | KeyCode::Char(' '))
                };
                key.filter(|key| !repeats_a_press(key))
                    .map(|key| InputEvent::KeyDown { key, modifiers })
            }
            WindowEvent::Ime(ime) => {
                let event = match ime {
                    Ime::Enabled => return None,
                    Ime::Preedit(text, cursor) => ImeEvent::Preedit {
                        text: text.clone(),
                        cursor: *cursor,
                    },
                    Ime::Commit(text) => ImeEvent::Commit(text.clone()),
                    Ime::Disabled => ImeEvent::Preedit {
                        text: String::new(),
                        cursor: None,
                    },
                };
                self.ime_composing =
                    matches!(&event, ImeEvent::Preedit { text, .. } if !text.is_empty());
                Some(InputEvent::Ime(event))
            }
            WindowEvent::HoveredFile(_) => {
                self.files_over = true;
                None
            }
            WindowEvent::HoveredFileCancelled => {
                self.files_over = false;
                Some(InputEvent::FilesLeave)
            }
            WindowEvent::DroppedFile(path) => {
                self.files_over = false;
                self.files_dropped.push(path.to_string_lossy().into_owned());
                None
            }
            _ => None,
        }
    }

    fn unaccented(&self, event: &KeyEvent) -> Key {
        // why: macOS turns Option chords into accented characters, which no shortcut can name.
        if self.modifiers.alt_key() {
            event.key_without_modifiers()
        } else {
            event.logical_key.clone()
        }
    }

    pub fn modifiers(&self) -> roger_core::Modifiers {
        map_modifiers(self.modifiers)
    }

    pub fn typed(&self, event: &WindowEvent) -> Option<InputEvent> {
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return None;
        };
        if self.modifiers.super_key() || self.modifiers.control_key() {
            return None;
        }
        let text = event.text.as_ref()?;
        let printable = !text.is_empty() && !text.chars().all(char::is_control);
        printable.then(|| InputEvent::TextInput(text.to_string()))
    }

    /// why: winit sends one event per file and none while they move, so drops are collected and
    /// the position is polled.
    pub fn poll_files(&mut self, window: &Window, zoom: f32) -> Option<InputEvent> {
        if !self.files_over && self.files_dropped.is_empty() {
            return None;
        }
        let point = roger_shell::pointer_in_window(window)
            .map_or(self.pointer, |at| Point::new(at.x / zoom, at.y / zoom));
        if self.files_dropped.is_empty() {
            Some(InputEvent::FilesHover { point })
        } else {
            Some(InputEvent::FilesDrop {
                point,
                paths: std::mem::take(&mut self.files_dropped),
            })
        }
    }

    pub fn files_over(&self) -> bool {
        self.files_over
    }

    pub fn terminal_route(
        &mut self,
        state: &AppState,
        event: &InputEvent,
        frame: &FrameOutput,
    ) -> Option<TerminalRoute> {
        let now = self.now();
        let focused = self.ui.focus.focused_test_id.as_deref();
        let pointer = self.ui.pointer();
        let clipboard = &mut self.clipboard;
        state.terminal_route(event, focused, pointer, now, frame, || {
            clipboard.read_text()
        })
    }

    pub fn terminal_edit(
        &mut self,
        state: &AppState,
        command: EditCommand,
    ) -> Option<Vec<UiAction>> {
        let focused = self.ui.focus.focused_test_id.as_deref();
        let clipboard = &mut self.clipboard;
        state.terminal_edit(command, focused, || clipboard.read_text())
    }

    pub fn handle(
        &mut self,
        event: &InputEvent,
        frame: &FrameOutput,
        measurer: &dyn TextMeasurer,
    ) -> Response {
        let now = self.now();
        self.ui.handle(
            event,
            &mut Host {
                frame,
                measurer,
                clipboard: &mut self.clipboard,
                now,
            },
        )
    }

    pub fn edit(
        &mut self,
        command: EditCommand,
        frame: &FrameOutput,
        measurer: &dyn TextMeasurer,
    ) -> Response {
        let now = self.now();
        self.ui.edit(
            command,
            &mut Host {
                frame,
                measurer,
                clipboard: &mut self.clipboard,
                now,
            },
        )
    }

    pub fn sync_ime(&mut self, window: &Window, frame: &FrameOutput, zoom: f32) {
        let area = self
            .ui
            .ime_area(frame)
            .map(|r| Rect::new(r.x * zoom, r.y * zoom, r.width * zoom, r.height * zoom));
        let field = area.and_then(|_| self.ui.focus.focused_test_id.clone());
        // why: turning it off is the only way to make the input method drop what it is composing.
        let stale = self.ime_composing && !self.ui.is_composing();
        if field != self.ime_field || stale {
            self.ime_composing = false;
            window.set_ime_allowed(false);
            window.set_ime_allowed(field.is_some());
            self.ime_field = field;
            self.ime_area = None;
        }
        if let Some(r) = area.filter(|_| area != self.ime_area) {
            window.set_ime_cursor_area(
                LogicalPosition::new(r.x, r.y),
                LogicalSize::new(r.width, r.height),
            );
            self.ime_area = area;
        }
    }

    pub fn assist(&mut self, command: A11yCommand, frame: &FrameOutput) -> Vec<UiAction> {
        match command {
            A11yCommand::Focus(id) => self.ui.command(UiCommand::Focus { id }, frame),
            A11yCommand::Press(id) => self.ui.press(&id, frame),
            A11yCommand::Reveal(id) => self.ui.command(UiCommand::ScrollIntoView { id }, frame),
            A11yCommand::Select { id, anchor, head } => {
                self.ui.select_text(&id, anchor, head, frame);
            }
            A11yCommand::ReplaceSelection { id, text } => self.ui.command(
                UiCommand::InsertText {
                    id,
                    text,
                    range: None,
                },
                frame,
            ),
            A11yCommand::SetText { id, text } => {
                let range = Some((0, self.ui.editors.text(&id).len()));
                self.ui
                    .command(UiCommand::InsertText { id, text, range }, frame);
            }
        }
        self.ui.take_actions()
    }
}

#[cfg(test)]
mod tests;
