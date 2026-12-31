use crate::link::WebLink;
use crate::source::FrameSource;
use crate::{surfaces, text_input};
use roger_core::{
    Color, FrameOutput, InputEvent, KeyCode, Modifiers, NativeAction, NativeEvent, Point, Size,
    UiAction, ViewMode,
};
use roger_kit::{Clipboard, Host, Interaction, MemoryClipboard};
use roger_state::clock::now_ms;
use roger_state::{AppState, BackendClient, BackendEffect, ClientAccess, WakeCallback};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::convert::Infallible;
use std::path::Path;
use std::rc::Rc;

const MAX_SETTLE_PASSES: usize = 6;

pub struct RogerFrame {
    state: AppState,
    tokens: TokenStore,
    fonts: FontEngine,
    ui: Interaction,
    clipboard: MemoryClipboard,
    link: Option<WebLink>,
    last: Option<Rc<FrameOutput>>,
    viewport: Size,
    started_ms: f64,
    editing: Option<String>,
}

fn now_sec() -> f64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0.0, |p| p.now())
        / 1000.0
}

impl RogerFrame {
    pub fn demo(fonts: FontEngine) -> Self {
        let mut state = AppState::demo();
        state.read_only = true;
        Self::with_state(state, fonts, None)
    }

    pub fn live(origin: &str, fonts: FontEngine, wake: WakeCallback) -> Self {
        let client = BackendClient::new(origin, None).with_access(ClientAccess::PairedDevice);
        let mut state = AppState::empty_live(origin, false);
        state.access = ClientAccess::PairedDevice;
        match roger_state::prefs::open_prefs(Path::new("")) {
            Ok(opened) => state.load_prefs(opened.prefs, true),
            Err(error) => web_sys::console::warn_1(&error.to_string().into()),
        }
        let link = WebLink::open(client, wake);
        Self::with_state(state, fonts, Some(link))
    }

    fn with_state(state: AppState, fonts: FontEngine, link: Option<WebLink>) -> Self {
        Self {
            state,
            tokens: TokenStore::embedded(),
            fonts,
            ui: Interaction::default(),
            clipboard: MemoryClipboard::default(),
            link,
            last: None,
            viewport: Size::new(390.0, 844.0),
            started_ms: now_sec() * 1000.0,
            editing: None,
        }
    }

    fn time_sec(&self) -> f32 {
        ((now_sec() * 1000.0 - self.started_ms) / 1000.0) as f32
    }

    fn render_once(&mut self) -> FrameOutput {
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        let time_sec = self.time_sec();
        let viewport = self.viewport;
        self.ui.advance(now_sec());
        self.state.set_slack_room(viewport.width, viewport.height);
        let Self {
            ui, state, fonts, ..
        } = self;
        let settled = ui.settle_with_text(&tokens, &*fonts, |ui| {
            Ok::<_, Infallible>(roger_views::render_view_with(
                state,
                &tokens,
                viewport,
                state.view_mode,
                time_sec,
                ui,
                0,
                &*fonts,
            ))
        });
        match settled {
            Ok(frame) => frame,
            Err(never) => match never {},
        }
    }

    fn apply(&mut self, actions: Vec<UiAction>, frame: &FrameOutput) {
        for action in actions {
            let first = self.state.apply_action(action);
            let rest = self.state.take_effects();
            for effect in first.into_iter().chain(rest) {
                self.run_effect(effect, frame);
            }
        }
    }

    fn run_queued(&mut self, frame: &FrameOutput) -> bool {
        let effects = self.state.take_effects();
        let any = !effects.is_empty();
        for effect in effects {
            self.run_effect(effect, frame);
        }
        any
    }

    fn run_effect(&mut self, effect: BackendEffect, frame: &FrameOutput) {
        match effect {
            BackendEffect::Ui(command) => self.ui.command(command, frame),
            BackendEffect::SavePrefs => {
                if let Err(error) = roger_state::prefs::save_prefs(Path::new(""), &self.state.prefs)
                {
                    web_sys::console::warn_1(&error.to_string().into());
                }
            }
            BackendEffect::Native(action) => run_native(action, &mut self.clipboard),
            other => {
                if let Some(link) = self.link.as_mut() {
                    link.run(other, &mut self.state);
                }
            }
        }
    }

    fn sync_text_input(&mut self, frame: &FrameOutput) {
        match self.ui.ime_area(frame) {
            Some(area) => {
                let field = &self.ui.focus.focused_test_id;
                let moved = self.editing != *field;
                text_input::place_text_input(surfaces::on_page(area), moved);
                if moved {
                    self.editing.clone_from(field);
                }
            }
            None => {
                if self.editing.take().is_some() {
                    text_input::blur_text_input();
                }
            }
        }
    }

    fn fallback_key(&mut self, key: KeyCode, modifiers: Modifiers, frame: &FrameOutput) {
        if modifiers != Modifiers::default() {
            return;
        }
        let action = match key {
            KeyCode::Enter => UiAction::SubmitActiveInput,
            KeyCode::Backspace => UiAction::BackspaceInput,
            KeyCode::Escape => {
                self.ui.focus.focused_test_id = None;
                UiAction::CloseOverlay
            }
            _ => return,
        };
        self.apply(vec![action], frame);
    }
}

impl FrameSource for RogerFrame {
    fn frame(&mut self, viewport: Size, _scale: f32, _time_sec: f64) -> Rc<FrameOutput> {
        self.viewport = viewport;
        self.state.tick(now_ms());
        if let Some(link) = self.link.as_mut() {
            link.drain(&mut self.state);
        }
        let mut frame = self.render_once();
        for _ in 0..MAX_SETTLE_PASSES {
            let queued = self.run_queued(&frame);
            let mut actions = self.ui.take_actions();
            if actions.is_empty() {
                let focused = self.ui.focus.focused_test_id.as_deref();
                actions = self.state.terminal_sync(&frame, focused, &self.fonts);
            }
            if actions.is_empty() && !queued {
                break;
            }
            self.apply(actions, &frame);
            frame = self.render_once();
        }
        self.sync_text_input(&frame);
        surfaces::sync(&frame.web_surfaces, viewport);
        let frame = Rc::new(frame);
        self.last = Some(Rc::clone(&frame));
        frame
    }

    fn input(&mut self, event: InputEvent) {
        if matches!(event, InputEvent::Resize(_)) {
            return;
        }
        let Some(frame) = self.last.clone() else {
            return;
        };
        self.state.tick(now_ms());
        self.state.note_user_activity();
        let now = now_sec();
        let clipboard = &mut self.clipboard;
        let route = self.state.terminal_route(
            &event,
            self.ui.focus.focused_test_id.as_deref(),
            self.ui.pointer(),
            now,
            &frame,
            || clipboard.read_text(),
        );
        if let Some(route) = route.as_ref().filter(|route| !route.toolkit) {
            self.apply(route.actions.clone(), &frame);
            return;
        }
        let mut response = self.ui.handle(
            &event,
            &mut Host {
                frame: &frame,
                measurer: &self.fonts,
                clipboard: &mut self.clipboard,
                now,
            },
        );
        if let Some(route) = route {
            response.actions.extend(route.actions);
            response.handled |= route.handled;
        }
        let handled = response.handled;
        self.apply(response.actions, &frame);
        if handled {
            return;
        }
        match event {
            InputEvent::KeyDown { key, modifiers } => self.fallback_key(key, modifiers, &frame),
            InputEvent::TextInput(text) => self.apply(vec![UiAction::TypeText(text)], &frame),
            _ => {}
        }
    }

    fn wants_redraw(&self) -> bool {
        let now = now_sec();
        self.ui.is_animating()
            || self.ui.is_settling(now)
            || self.link.as_ref().is_some_and(WebLink::has_pending)
    }

    fn types_at(&self, point: Point) -> bool {
        let (Some(frame), Some(id)) = (&self.last, &self.editing) else {
            return false;
        };
        frame
            .interaction
            .editor(id)
            .is_some_and(|editor| editor.viewport.contains(point))
    }

    fn background(&self) -> Color {
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        match self.state.view_mode {
            ViewMode::QuickEntry => Color::TRANSPARENT,
            ViewMode::Main => tokens.bg_sidebar,
        }
    }

    fn status(&self) -> String {
        format!("{:?}", self.state.connection)
    }

    fn attributes(&self) -> Vec<(&'static str, String)> {
        let shell = &self.state.features.shell;
        let card = self.state.selected_deck_card();
        vec![
            ("data-tab", shell.compact_tab.slug().to_string()),
            ("data-card", card.map_or_else(String::new, |card| card.task_id)),
            ("data-notices", shell.toasts.len().to_string()),
        ]
    }

    fn next_wake_ms(&self) -> Option<i64> {
        self.state.next_tick_in()
    }

    fn wake(&mut self) -> bool {
        let Some(frame) = self.last.clone() else {
            return true;
        };
        let changed = self.state.tick(now_ms());
        self.run_queued(&frame) || changed
    }

    fn set_visible(&mut self, visible: bool) {
        self.state
            .apply_native_event(NativeEvent::WindowFocused(visible));
    }
}

fn run_native(action: NativeAction, clipboard: &mut MemoryClipboard) {
    let Some(window) = web_sys::window() else {
        return;
    };
    match action {
        NativeAction::OpenExternal(url) => {
            let _ = window.open_with_url_and_target(&url, "_blank");
        }
        NativeAction::CopyText(text) => {
            clipboard.write_text(&text);
            let _ = window.navigator().clipboard().write_text(&text);
        }
        NativeAction::SaveAttachment { url, .. } | NativeAction::CopyImage { url } => {
            let _ = window.open_with_url_and_target(&url, "_blank");
        }
        _ => {}
    }
}
