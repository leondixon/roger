use crate::{AppState, BackendEffect};
use base64::Engine;
use roger_core::{
    CursorKind, FrameOutput, ImeEvent, InputEvent, InspectorAction, KeyCode, Modifiers,
    NativeAction, Point, PointerButton, Size, TerminalAction, TextMeasurer, ThemeMode, UiAction,
    UiCommand,
};
use roger_kit::editor::EditCommand;
use roger_kit::terminal::{CellSize, TermKey, Terminal};
use roger_kit::EditState;
use roger_layout::Element;
use roger_protocol::{RunCommand, TerminalBufferResponse};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

const SCREEN_PREFIX: &str = "terminal-screen:";
const FONT_SIZE: f32 = 12.5;
const CELL_HEIGHT: f32 = 20.0;
const MAX_PENDING_BYTES: usize = 256 * 1024;
const DOUBLE_CLICK_SECS: f64 = 0.4;
const DOUBLE_CLICK_DISTANCE: f32 = 5.0;
// why: the backend refuses smaller grids.
const MIN_COLS: u16 = 10;
const MIN_ROWS: u16 = 2;
// why: below this the view is being laid out, and resizing to it would garble the program.
const MIN_VIEW: Size = Size::new(40.0, 20.0);

pub fn terminal_screen_id(terminal_id: &str) -> String {
    format!("{SCREEN_PREFIX}{terminal_id}")
}

#[derive(Default)]
struct Core {
    term: Option<Terminal>,
    pending: Vec<u8>,
}

impl Core {
    fn hold(&mut self, bytes: &[u8]) {
        self.pending.extend_from_slice(bytes);
        if self.pending.len() > MAX_PENDING_BYTES {
            // why: cutting at a line keeps escape codes whole. Halving keeps the copy rare.
            let earliest = self.pending.len() - MAX_PENDING_BYTES / 2;
            let line = self.pending[earliest..].iter().position(|b| *b == b'\n');
            self.pending
                .drain(..earliest + line.map_or(0, |line| line + 1));
        }
    }
}

#[derive(Clone, Default)]
struct Emulator(Arc<Mutex<Core>>);

impl Emulator {
    fn lock(&self) -> MutexGuard<'_, Core> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for Emulator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Emulator")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSession {
    pub exited: bool,
    pub exit_code: Option<i32>,
    pub loaded: bool,
    pub screen: Option<Arc<Element>>,
    cell: Size,
    view: Size,
    focused: bool,
    theme: ThemeMode,
    dirty: bool,
    mounted: bool,
    #[serde(skip)]
    emulator: Emulator,
}

impl TerminalSession {
    pub fn view_size(&self) -> Size {
        self.view
    }

    pub fn visible_text(&self) -> Option<String> {
        let core = self.emulator.lock();
        core.term
            .as_ref()
            .map(|term| term.visible_lines().join("\n"))
    }

    fn selected_text(&self) -> Option<String> {
        self.emulator.lock().term.as_ref()?.selected_text()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Terminal) -> R) -> Option<R> {
        self.emulator.lock().term.as_mut().map(f)
    }

    fn cell_size(&self) -> CellSize {
        CellSize {
            font_size: FONT_SIZE,
            width: self.cell.width,
            height: self.cell.height,
        }
    }

    fn repaint(&mut self) {
        let mut core = self.emulator.lock();
        let Some(term) = core.term.as_mut() else {
            return;
        };
        let text = term.visible_lines().join("\n");
        let screen = term
            .view(self.focused)
            .with_label("Interactive terminal")
            .with_value(text)
            .with_cursor(CursorKind::Text);
        self.screen = Some(Arc::new(screen));
        self.dirty = false;
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut core = self.emulator.lock();
        self.dirty = true;
        match core.term.as_mut() {
            Some(term) => term.feed(bytes),
            None => {
                core.hold(bytes);
                Vec::new()
            }
        }
    }

    fn replay(&mut self, bytes: &[u8]) {
        let cell = self.cell_size();
        let mut core = self.emulator.lock();
        self.dirty = true;
        if core.term.is_some() {
            let mut term = Terminal::new(cell, self.theme);
            term.fit(self.view);
            term.feed(bytes);
            core.term = Some(term);
        } else {
            core.pending.clear();
            core.hold(bytes);
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalState {
    pub sessions: HashMap<String, TerminalSession>,
    pressed: Option<String>,
    last_click: Option<(f64, Point, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TerminalRoute {
    pub actions: Vec<UiAction>,
    pub handled: bool,
    pub toolkit: bool,
}

impl TerminalRoute {
    fn used(action: Option<TerminalAction>) -> Self {
        Self {
            actions: action.map(UiAction::from).into_iter().collect(),
            handled: true,
            toolkit: false,
        }
    }

    fn shared(action: TerminalAction) -> Self {
        Self {
            toolkit: true,
            ..Self::used(Some(action))
        }
    }

    // why: the window sends the typed characters itself, after keyboard layout and dead keys.
    fn typed_later() -> Self {
        Self {
            actions: Vec::new(),
            handled: false,
            toolkit: false,
        }
    }
}

impl AppState {
    pub(crate) fn apply_terminal(&mut self, action: TerminalAction) -> Option<BackendEffect> {
        match action {
            TerminalAction::Key { id, key, modifiers } => {
                let session = self.features.terminal.sessions.get_mut(&id)?;
                let page = f32::from(session.with(|term| term.grid_size().1)?);
                let scroll = match key {
                    KeyCode::PageUp if modifiers.shift => Some(1.0),
                    KeyCode::PageDown if modifiers.shift => Some(-1.0),
                    _ => None,
                };
                session.dirty = true;
                if let Some(direction) = scroll {
                    let dy = direction * page * session.cell.height;
                    let bytes = session
                        .with(|term| term.wheel(dy, Point::default(), Modifiers::default()))?;
                    return self.type_into_terminal(id, bytes);
                }
                let bytes = session.with(|term| term.key(TermKey::from(key), modifiers))?;
                self.type_into_terminal(id, bytes)
            }
            TerminalAction::Text { id, text } => {
                let session = self.features.terminal.sessions.get_mut(&id)?;
                session.dirty = true;
                let bytes = session.with(|term| term.text(&text))?;
                self.type_into_terminal(id, bytes)
            }
            TerminalAction::Paste { id, text } => {
                let session = self.features.terminal.sessions.get_mut(&id)?;
                session.dirty = true;
                let bytes = session.with(|term| term.paste(&text))?;
                self.type_into_terminal(id, bytes)
            }
            TerminalAction::Copy(id) => {
                let text = self.features.terminal.sessions.get(&id)?.selected_text()?;
                Some(BackendEffect::Native(NativeAction::CopyText(text)))
            }
            TerminalAction::SelectAll(id) => {
                let session = self.features.terminal.sessions.get_mut(&id)?;
                session.dirty = true;
                session.with(Terminal::select_all);
                None
            }
            TerminalAction::PointerDown {
                id,
                at,
                time,
                modifiers,
            } => {
                let clicks = match self.features.terminal.last_click {
                    Some((before, point, count))
                        if time - before <= DOUBLE_CLICK_SECS
                            && (at.x - point.x).hypot(at.y - point.y) <= DOUBLE_CLICK_DISTANCE =>
                    {
                        count + 1
                    }
                    _ => 1,
                };
                self.features.terminal.last_click = Some((time, at, clicks));
                self.features.terminal.pressed = Some(id.clone());
                let session = self.features.terminal.sessions.get_mut(&id)?;
                session.dirty = true;
                let bytes = session.with(|term| term.pointer_down(at, clicks, modifiers))?;
                self.type_into_terminal(id, bytes)
            }
            TerminalAction::PointerDrag { id, at, modifiers } => {
                let session = self.features.terminal.sessions.get_mut(&id)?;
                session.dirty = true;
                let bytes = session.with(|term| term.pointer_drag(at, modifiers))?;
                self.type_into_terminal(id, bytes)
            }
            TerminalAction::PointerUp { id, at, modifiers } => {
                self.features.terminal.pressed = None;
                let session = self.features.terminal.sessions.get_mut(&id)?;
                let bytes = session.with(|term| term.pointer_up(at, modifiers))?;
                self.type_into_terminal(id, bytes)
            }
            TerminalAction::Wheel { id, dy, at } => {
                let session = self.features.terminal.sessions.get_mut(&id)?;
                session.dirty = true;
                let bytes = session.with(|term| term.wheel(dy, at, Modifiers::default()))?;
                self.type_into_terminal(id, bytes)
            }
            TerminalAction::Layout {
                id,
                cell,
                view,
                focused,
            } => self.layout_terminal(id, cell, view, focused),
            TerminalAction::Reload(id) => self.request(RunCommand::TerminalBuffer { id }),
            TerminalAction::Hidden(id) => {
                self.features.terminal.sessions.get_mut(&id)?.mounted = false;
                None
            }
        }
    }

    pub(crate) fn open_terminal(&mut self, id: &str) {
        if id.is_empty() || self.features.terminal.sessions.contains_key(id) {
            return;
        }
        self.features
            .terminal
            .sessions
            .insert(id.to_string(), TerminalSession::default());
        self.enqueue(RunCommand::TerminalBuffer { id: id.to_string() });
    }

    pub(crate) fn forget_terminal(&mut self, id: &str) {
        self.features.terminal.sessions.remove(id);
    }

    pub fn reload_terminals(&mut self) {
        let ids: Vec<String> = self.features.terminal.sessions.keys().cloned().collect();
        for id in ids {
            self.enqueue(RunCommand::TerminalBuffer { id });
        }
    }

    pub(crate) fn receive_terminal_output(&mut self, id: &str, data_b64: &str) {
        let Some(bytes) = decode(id, data_b64) else {
            return;
        };
        let Some(session) = self.features.terminal.sessions.get_mut(id) else {
            return;
        };
        let replies = session.feed(&bytes);
        if let Some(effect) = self.answer_terminal(id.to_string(), replies) {
            self.pending_effects.push(effect);
        }
    }

    pub(crate) fn receive_terminal_buffer(&mut self, buffer: TerminalBufferResponse) {
        let Some(bytes) = decode(&buffer.id, &buffer.data_b64) else {
            return;
        };
        let term_id = buffer.id.clone();
        let exit_code = buffer.exit_code;
        let session = self
            .features
            .terminal
            .sessions
            .entry(buffer.id)
            .or_default();
        session.replay(&bytes);
        session.loaded = true;
        session.exited = buffer.status != "running";
        session.exit_code = exit_code;
        if let Some(code) = exit_code {
            self.record_script_exit_code(&term_id, code);
        }
    }

    pub(crate) fn terminal_exited(&mut self, id: &str, exit_code: Option<i32>) {
        if let Some(session) = self.features.terminal.sessions.get_mut(id) {
            session.exited = true;
            session.exit_code = exit_code;
        }
        if let Some(code) = exit_code {
            self.record_script_exit_code(id, code);
        }
    }

    fn record_script_exit_code(&mut self, terminal_id: &str, code: i32) {
        if let Some(artifact_id) = self
            .features
            .scripts
            .run
            .as_ref()
            .filter(|run| run.terminal_id.as_deref() == Some(terminal_id))
            .map(|run| run.artifact_id.clone())
        {
            self.features.scripts.exit_codes.insert(artifact_id, code);
        }
    }

    fn layout_terminal(
        &mut self,
        id: String,
        cell: Size,
        view: Size,
        focused: bool,
    ) -> Option<BackendEffect> {
        let theme = self.theme;
        let session = self.features.terminal.sessions.get_mut(&id)?;
        let appeared = !std::mem::replace(&mut session.mounted, true);
        session.cell = cell;
        session.view = view;
        session.focused = focused;
        session.theme = theme;
        let size = session.cell_size();
        let (resized, replies) = {
            let mut core = session.emulator.lock();
            let is_new = core.term.is_none();
            let pending = std::mem::take(&mut core.pending);
            let term = core.term.get_or_insert_with(|| Terminal::new(size, theme));
            term.set_theme(theme);
            let resized = term.fit(view).or_else(|| is_new.then(|| term.grid_size()));
            // why: queries in replayed output were answered when it was first printed.
            term.feed(&pending);
            let replies = match term.sync_deadline() {
                Some(at) if at <= Instant::now() => term.finish_sync(),
                _ => Vec::new(),
            };
            (resized, replies)
        };
        session.repaint();
        if appeared && !focused {
            let id = terminal_screen_id(&id);
            self.pending_effects
                .push(BackendEffect::Ui(UiCommand::Focus { id }));
        }
        let exited = session.exited;
        if let Some((cols, rows)) = resized.filter(|_| !exited) {
            let resize = self.apply_inspector(InspectorAction::ResizeTerminal {
                id: id.clone(),
                cols: cols.max(MIN_COLS),
                rows: rows.max(MIN_ROWS),
            });
            self.pending_effects.extend(resize);
        }
        self.answer_terminal(id, replies)
    }

    fn type_into_terminal(&mut self, id: String, bytes: Vec<u8>) -> Option<BackendEffect> {
        let session = self.features.terminal.sessions.get(&id)?;
        if bytes.is_empty() || session.exited {
            return None;
        }
        self.apply_inspector(InspectorAction::TerminalInput {
            id,
            data: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }

    fn answer_terminal(&mut self, id: String, bytes: Vec<u8>) -> Option<BackendEffect> {
        if self.read_only {
            return None;
        }
        self.type_into_terminal(id, bytes)
    }

    fn is_terminal_running(&self, id: &str) -> bool {
        let Some(session) = self.features.terminal.sessions.get(id) else {
            return false;
        };
        if session.exited {
            return false;
        }
        !self
            .features
            .inspector
            .runs
            .values()
            .any(|run| run.terminal_id == id && run.status != "running")
    }

    fn focused_terminal(&self, focused: Option<&str>) -> Option<(&str, &TerminalSession)> {
        let id = focused?.strip_prefix(SCREEN_PREFIX)?;
        let (id, session) = self.features.terminal.sessions.get_key_value(id)?;
        session.screen.as_ref()?;
        Some((id, session))
    }

    fn terminal_under<'f>(&self, frame: &'f FrameOutput, point: Point) -> Option<(&'f str, Point)> {
        let hit = frame.hit_test(point)?;
        let id = hit.test_id.as_deref()?.strip_prefix(SCREEN_PREFIX)?;
        self.features.terminal.sessions.get(id)?;
        let at = Point::new(point.x - hit.bounds.x, point.y - hit.bounds.y);
        Some((id, at))
    }

    fn pressed_at(&self, frame: &FrameOutput, point: Point) -> Option<(String, Point)> {
        let id = self.features.terminal.pressed.clone()?;
        let screen = frame.ui_tree.find_by_test_id(&terminal_screen_id(&id))?;
        let at = Point::new(point.x - screen.bounds.x, point.y - screen.bounds.y);
        Some((id, at))
    }

    pub fn terminal_route(
        &self,
        event: &InputEvent,
        focused: Option<&str>,
        pointer: Option<Point>,
        time: f64,
        frame: &FrameOutput,
        clipboard: impl FnOnce() -> Option<String>,
    ) -> Option<TerminalRoute> {
        match event {
            InputEvent::KeyDown { key, modifiers } => {
                if *key == KeyCode::Escape {
                    let id = focused?.strip_prefix(SCREEN_PREFIX)?;
                    if !self.is_terminal_running(id) {
                        return None;
                    }
                    let session = self.features.terminal.sessions.get(id)?;
                    let action = session.screen.as_ref().map(|_| TerminalAction::Key {
                        id: id.to_string(),
                        key: *key,
                        modifiers: *modifiers,
                    });
                    return Some(TerminalRoute::used(action));
                }
                let (id, _) = self.focused_terminal(focused)?;
                let id = id.to_string();
                if modifiers.cmd {
                    let action = match key {
                        KeyCode::Char('c' | 'C') => Some(TerminalAction::Copy(id)),
                        KeyCode::Char('a' | 'A') => Some(TerminalAction::SelectAll(id)),
                        KeyCode::Char('v' | 'V') => {
                            clipboard().map(|text| TerminalAction::Paste { id, text })
                        }
                        _ => return None,
                    };
                    return Some(TerminalRoute::used(action));
                }
                if matches!(key, KeyCode::Char(_)) && !modifiers.ctrl {
                    return Some(TerminalRoute::typed_later());
                }
                Some(TerminalRoute::used(Some(TerminalAction::Key {
                    id,
                    key: *key,
                    modifiers: *modifiers,
                })))
            }
            InputEvent::TextInput(text) | InputEvent::Ime(ImeEvent::Commit(text)) => {
                let (id, _) = self.focused_terminal(focused)?;
                Some(TerminalRoute::used(Some(TerminalAction::Text {
                    id: id.to_string(),
                    text: text.clone(),
                })))
            }
            InputEvent::Ime(ImeEvent::Preedit { .. }) => {
                self.focused_terminal(focused)?;
                Some(TerminalRoute::used(None))
            }
            InputEvent::PointerDown {
                point,
                button: PointerButton::Primary,
                modifiers,
            } => {
                let (id, at) = self.terminal_under(frame, *point)?;
                Some(TerminalRoute::shared(TerminalAction::PointerDown {
                    id: id.to_string(),
                    at,
                    time,
                    modifiers: *modifiers,
                }))
            }
            InputEvent::PointerMove(point) => {
                let (id, at) = self.pressed_at(frame, *point)?;
                Some(TerminalRoute::shared(TerminalAction::PointerDrag {
                    id,
                    at,
                    modifiers: Modifiers::default(),
                }))
            }
            InputEvent::PointerUp {
                point,
                button: PointerButton::Primary,
            } => {
                let (id, at) = self.pressed_at(frame, *point)?;
                Some(TerminalRoute::shared(TerminalAction::PointerUp {
                    id,
                    at,
                    modifiers: Modifiers::default(),
                }))
            }
            InputEvent::Scroll { delta_y, .. } => {
                let (id, at) = self.terminal_under(frame, pointer?)?;
                Some(TerminalRoute::used(Some(TerminalAction::Wheel {
                    id: id.to_string(),
                    dy: -delta_y,
                    at,
                })))
            }
            _ => None,
        }
    }

    pub fn terminal_edit(
        &self,
        command: EditCommand,
        focused: Option<&str>,
        clipboard: impl FnOnce() -> Option<String>,
    ) -> Option<Vec<UiAction>> {
        let (id, _) = self.focused_terminal(focused)?;
        let id = id.to_string();
        let action = match command {
            EditCommand::Copy => Some(TerminalAction::Copy(id)),
            EditCommand::SelectAll => Some(TerminalAction::SelectAll(id)),
            EditCommand::Paste | EditCommand::PasteText => {
                clipboard().map(|text| TerminalAction::Paste { id, text })
            }
            _ => None,
        };
        Some(action.map(UiAction::from).into_iter().collect())
    }

    pub fn terminal_edit_state(&self, focused: Option<&str>) -> Option<EditState> {
        let (_, session) = self.focused_terminal(focused)?;
        Some(EditState {
            can_undo: false,
            can_redo: false,
            has_selection: session.selected_text().is_some(),
            has_text: true,
        })
    }

    pub fn terminal_sync(
        &self,
        frame: &FrameOutput,
        focused: Option<&str>,
        measurer: &dyn TextMeasurer,
    ) -> Vec<UiAction> {
        let mut actions = Vec::new();
        let mut shown = Vec::new();
        for node in &frame.ui_tree.nodes {
            let screen_id = node.test_id.as_deref();
            let Some(id) = screen_id.and_then(|test_id| test_id.strip_prefix(SCREEN_PREFIX)) else {
                continue;
            };
            let Some(session) = self.features.terminal.sessions.get(id) else {
                continue;
            };
            shown.push(id);
            let view = Size::new(node.bounds.width, node.bounds.height);
            if view.width < MIN_VIEW.width || view.height < MIN_VIEW.height {
                continue;
            }
            let is_focused = focused == screen_id;
            let is_stale = session.screen.is_none()
                || !session.mounted
                || session.dirty
                || session.view != view
                || session.focused != is_focused
                || session.theme != self.theme;
            if !is_stale {
                continue;
            }
            let cell = if session.cell.width > 0.0 {
                session.cell
            } else {
                let cell = CellSize::measure(measurer, FONT_SIZE);
                Size::new(cell.width, CELL_HEIGHT)
            };
            actions.push(
                TerminalAction::Layout {
                    id: id.to_string(),
                    cell,
                    view,
                    focused: is_focused,
                }
                .into(),
            );
        }
        let gone = |(id, session): &(&String, &TerminalSession)| {
            session.mounted && !shown.contains(&id.as_str())
        };
        let hidden = self.features.terminal.sessions.iter().filter(gone);
        actions.extend(hidden.map(|(id, _)| TerminalAction::Hidden(id.clone()).into()));
        actions
    }
}

fn decode(id: &str, data_b64: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(data_b64)
        .inspect_err(|error| tracing::warn!(%error, %id, "ignoring malformed terminal output"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionStatus;
    use roger_protocol::{ApiCommand, ClientWsMessage};

    fn encoded(text: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    fn buffer(id: &str, output: &str, status: &str) -> TerminalBufferResponse {
        TerminalBufferResponse {
            id: id.into(),
            data_b64: encoded(output),
            status: status.into(),
            exit_code: (status != "running").then_some(3),
        }
    }

    fn layout(state: &mut AppState, width: f32) -> Vec<BackendEffect> {
        let action = TerminalAction::Layout {
            id: "t".into(),
            cell: Size::new(8.0, 17.0),
            view: Size::new(width, 186.0),
            focused: true,
        };
        let first = state.apply_action(action.into());
        first.into_iter().chain(state.take_effects()).collect()
    }

    fn open(output: &str) -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.connection = ConnectionStatus::Connected;
        state.open_terminal("t");
        state.take_effects();
        let read: ApiCommand = RunCommand::TerminalBuffer { id: "t".into() }.into();
        let reply = serde_json::to_value(buffer("t", output, "running")).unwrap();
        let response = read.decode(reply).unwrap();
        state.apply_response(&read, response);
        layout(&mut state, 340.0);
        state
    }

    fn input(data: &str) -> BackendEffect {
        BackendEffect::Socket(ClientWsMessage::TerminalInput {
            id: "t".into(),
            data: data.into(),
        })
    }

    fn act(state: &mut AppState, action: TerminalAction) -> Option<BackendEffect> {
        state.apply_action(action.into())
    }

    fn key(state: &mut AppState, key: KeyCode, modifiers: Modifiers) -> Option<BackendEffect> {
        let id = "t".into();
        act(state, TerminalAction::Key { id, key, modifiers })
    }

    fn text(state: &AppState) -> String {
        state.features.terminal.sessions["t"]
            .visible_text()
            .unwrap_or_default()
    }

    #[test]
    fn a_session_is_read_once_and_shows_what_it_printed() {
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.connection = ConnectionStatus::Connected;
        state.open_terminal("t");
        state.open_terminal("t");
        let read = BackendEffect::Api(Box::new(ApiCommand::Run(RunCommand::TerminalBuffer {
            id: "t".into(),
        })));
        assert_eq!(state.take_effects(), [read]);
        state.receive_terminal_output("t", &encoded("early\r\n"));
        state.receive_terminal_buffer(buffer("t", "early\r\nlater\r\n", "running"));
        let effects = layout(&mut state, 340.0);
        assert!(text(&state).starts_with("early\nlater"));
        let resize = ClientWsMessage::TerminalResize {
            id: "t".into(),
            cols: 40,
            rows: 10,
        };
        assert_eq!(effects, [BackendEffect::Socket(resize)]);
        assert!(layout(&mut state, 340.0).is_empty());
        let wider = ClientWsMessage::TerminalResize {
            id: "t".into(),
            cols: 60,
            rows: 10,
        };
        assert_eq!(layout(&mut state, 500.0), [BackendEffect::Socket(wider)]);
    }

    #[test]
    fn typing_and_control_keys_reach_the_program() {
        let mut state = open("$ ");
        let none = Modifiers::default();
        let ctrl = Modifiers { ctrl: true, ..none };
        let typed = TerminalAction::Text {
            id: "t".into(),
            text: "echo hi".into(),
        };
        assert_eq!(act(&mut state, typed), Some(input("echo hi")));
        assert_eq!(key(&mut state, KeyCode::Enter, none), Some(input("\r")));
        assert_eq!(
            key(&mut state, KeyCode::Char('c'), ctrl),
            Some(input("\x03"))
        );
        assert_eq!(key(&mut state, KeyCode::Up, none), Some(input("\x1b[A")));
        let paste = TerminalAction::Paste {
            id: "t".into(),
            text: "a\nb".into(),
        };
        assert_eq!(act(&mut state, paste), Some(input("a\rb")));
    }

    #[test]
    fn a_terminal_takes_focus_when_it_appears_and_not_again() {
        let mut state = open("$ ");
        let unfocused = |state: &mut AppState| {
            let action = TerminalAction::Layout {
                id: "t".into(),
                cell: Size::new(8.0, 17.0),
                view: Size::new(340.0, 186.0),
                focused: false,
            };
            state.apply_action(action.into());
            let id = terminal_screen_id("t");
            let focus = BackendEffect::Ui(UiCommand::Focus { id });
            state.take_effects().contains(&focus)
        };
        assert!(!unfocused(&mut state));
        act(&mut state, TerminalAction::Hidden("t".into()));
        assert!(unfocused(&mut state));
        assert!(!unfocused(&mut state));
    }

    #[test]
    fn a_program_query_is_answered_only_for_new_output() {
        let mut state = open("\x1b[6n");
        assert!(state.take_effects().is_empty());
        state.receive_terminal_output("t", &encoded("\x1b[6n"));
        assert_eq!(state.take_effects(), [input("\x1b[1;1R")]);
    }

    #[test]
    fn read_only_and_ended_sessions_take_no_input() {
        let mut state = open("$ ");
        state.read_only = true;
        assert_eq!(key(&mut state, KeyCode::Enter, Modifiers::default()), None);
        assert!(state
            .status_toast
            .as_deref()
            .unwrap_or_default()
            .contains("Read-only"));
        state.read_only = false;
        state.terminal_exited("t", Some(0));
        assert_eq!(key(&mut state, KeyCode::Enter, Modifiers::default()), None);
    }

    #[test]
    fn selected_output_is_copied() {
        let mut state = open("copy me\r\n");
        assert_eq!(act(&mut state, TerminalAction::Copy("t".into())), None);
        let down = |time| TerminalAction::PointerDown {
            id: "t".into(),
            at: Point::new(14.0, 12.0),
            time,
            modifiers: Modifiers::default(),
        };
        act(&mut state, down(1.0));
        act(&mut state, down(1.1));
        assert_eq!(
            act(&mut state, TerminalAction::Copy("t".into())),
            Some(BackendEffect::Native(NativeAction::CopyText("copy".into())))
        );
    }

    #[test]
    fn scrollback_is_reached_with_the_wheel() {
        let lines: String = (0..100).map(|n| format!("line {n}\r\n")).collect();
        let mut state = open(&lines);
        assert!(text(&state).contains("line 99"));
        let wheel = TerminalAction::Wheel {
            id: "t".into(),
            dy: 17.0 * 200.0,
            at: Point::default(),
        };
        assert_eq!(act(&mut state, wheel), None);
        assert!(text(&state).starts_with("line 0\n"));
    }

    #[test]
    fn a_reconnect_reads_the_scrollback_again_and_replaces_the_screen() {
        let mut state = open("before\r\n");
        state.reload_terminals();
        assert_eq!(state.take_effects().len(), 1);
        state.receive_terminal_buffer(buffer("t", "before\r\nwhile away\r\n", "exited"));
        layout(&mut state, 340.0);
        assert!(text(&state).starts_with("before\nwhile away\n"));
        let session = &state.features.terminal.sessions["t"];
        assert_eq!((session.exited, session.exit_code), (true, Some(3)));
    }

    #[test]
    fn escape_swallows_and_sends_esc_only_while_run_is_active_and_terminal_focused() {
        use roger_protocol::TaskTestRun;

        let mut state = open("$ ");
        state.features.inspector.runs.insert(
            "task-1".into(),
            TaskTestRun {
                id: "run-1".into(),
                task_id: "task-1".into(),
                terminal_id: "t".into(),
                status: "running".into(),
                ..Default::default()
            },
        );
        let screen_id = terminal_screen_id("t");
        let esc = InputEvent::KeyDown {
            key: KeyCode::Escape,
            modifiers: Modifiers::default(),
        };
        let frame = FrameOutput::default();

        let active = state.terminal_route(&esc, Some(&screen_id), None, 0.0, &frame, || None);
        assert_eq!(
            active,
            Some(TerminalRoute::used(Some(TerminalAction::Key {
                id: "t".into(),
                key: KeyCode::Escape,
                modifiers: Modifiers::default(),
            })))
        );
        assert_eq!(
            key(&mut state, KeyCode::Escape, Modifiers::default()),
            Some(input("\x1b"))
        );

        let outside = state.terminal_route(&esc, Some("run-stop"), None, 0.0, &frame, || None);
        assert_eq!(outside, None);

        state
            .features
            .terminal
            .sessions
            .get_mut("t")
            .unwrap()
            .screen = None;
        let mounting = state.terminal_route(&esc, Some(&screen_id), None, 0.0, &frame, || None);
        assert_eq!(mounting, Some(TerminalRoute::used(None)));

        state
            .features
            .inspector
            .runs
            .get_mut("task-1")
            .unwrap()
            .status = "exited".into();
        let exited = state.terminal_route(&esc, Some(&screen_id), None, 0.0, &frame, || None);
        assert_eq!(exited, None);
    }
}
