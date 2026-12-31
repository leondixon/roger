use crate::link::Link;
use crate::session::SessionConfig;
use crate::wire::{ServerMessage, Status};
use roger_core::{
    Color, FrameOutput, InputEvent, KeyCode, LayerKind, Modifiers, NativeAction, NativeEvent,
    PaintList, Rect, Size, UiAction, ViewMode, WebSurface,
};
use roger_kit::{Clipboard, Host, Interaction, MemoryClipboard};
use roger_state::clock::now_ms;
use roger_state::{AppState, BackendClient, BackendEffect, ClientAccess, WakeCallback};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use url::Url;

const MAX_SETTLE_PASSES: usize = 6;
const MAX_SIDE: f32 = 8192.0;
// why: the keyboard has to rise within this tap, before the field it opens is on the phone.
const OPENS_A_TEXT_FIELD: [&str; 1] = ["compact-new-thread"];
const MIN_TICK: Duration = Duration::from_millis(100);

fn shared_fonts() -> Arc<FontEngine> {
    static FONTS: OnceLock<Arc<FontEngine>> = OnceLock::new();
    Arc::clone(FONTS.get_or_init(|| Arc::new(crate::fonts())))
}

pub(crate) struct Screen {
    state: AppState,
    tokens: TokenStore,
    fonts: Arc<FontEngine>,
    ui: Interaction,
    clipboard: MemoryClipboard,
    link: Option<Link>,
    public_origin: String,
    prefs_dir: PathBuf,
    messages: Vec<ServerMessage>,
    last: Rc<FrameOutput>,
    // why: `stale` means the state changed since `last`; `moved` only the pointer or a scroll.
    stale: bool,
    moved: bool,
    viewport: Size,
    started: Instant,
    ticked: Instant,
}

impl Screen {
    pub(crate) fn open(config: SessionConfig, wake: WakeCallback) -> Self {
        let SessionConfig {
            backend,
            public_origin,
            prefs_dir,
        } = config;
        let (mut state, link) = match backend {
            Some(access) => {
                let mut state = AppState::empty_live(public_origin.clone(), false);
                load_prefs(&mut state, &prefs_dir);
                let client = BackendClient::with_headers(access.base_url, access.headers)
                    .with_access(ClientAccess::PairedDevice);
                (state, Some(Link::open(client, wake)))
            }
            None => {
                let mut state = AppState::demo();
                state.read_only = true;
                state.backend_url.clone_from(&public_origin);
                (state, None)
            }
        };
        state.access = ClientAccess::PairedDevice;
        Self {
            state,
            tokens: TokenStore::embedded(),
            fonts: shared_fonts(),
            ui: Interaction::default(),
            clipboard: MemoryClipboard::default(),
            link,
            public_origin,
            prefs_dir,
            messages: Vec::new(),
            last: Rc::default(),
            stale: true,
            moved: false,
            viewport: Size::new(390.0, 844.0),
            started: Instant::now(),
            ticked: Instant::now(),
        }
    }

    fn now(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub(crate) fn resize(&mut self, viewport: Size) {
        let side = |length: f32| {
            if length.is_nan() {
                1.0
            } else {
                length.clamp(1.0, MAX_SIDE)
            }
        };
        self.viewport = Size::new(side(viewport.width), side(viewport.height));
        self.stale = true;
    }

    pub(crate) fn drain(&mut self) -> bool {
        let Some(link) = self.link.as_mut() else {
            return false;
        };
        let changed = link.drain(&mut self.state);
        if changed {
            self.stale = true;
            self.run_queued(&Rc::clone(&self.last));
        }
        changed
    }

    fn run_queued(&mut self, frame: &FrameOutput) -> bool {
        let effects = self.state.take_effects();
        let any = !effects.is_empty();
        for effect in effects {
            self.run_effect(effect, frame);
        }
        any
    }

    pub(crate) fn tick(&mut self) -> bool {
        self.ticked = Instant::now();
        let changed = self.state.tick(now_ms());
        let changed = self.run_queued(&Rc::clone(&self.last)) || changed;
        self.stale |= changed;
        changed
    }

    // why: a phone in a pocket should not keep polling; it catches up when it is shown again.
    pub(crate) fn next_tick(&self) -> Option<Instant> {
        let wait = self
            .state
            .next_tick_in()
            .filter(|_| self.state.native.window_focused)?;
        let wait = Duration::from_millis(u64::try_from(wait).unwrap_or(0));
        Some(self.ticked + wait.max(MIN_TICK))
    }

    pub(crate) fn set_visible(&mut self, visible: bool) {
        self.state
            .apply_native_event(NativeEvent::WindowFocused(visible));
        self.run_queued(&Rc::clone(&self.last));
        self.stale = true;
    }

    pub(crate) fn layout(&mut self) {
        self.tick();
        self.drain();
        let mut frame = self.render_once();
        for _ in 0..MAX_SETTLE_PASSES {
            let queued = self.run_queued(&frame);
            let mut actions = self.ui.take_actions();
            if actions.is_empty() {
                let focused = self.ui.focus.focused_test_id.as_deref();
                actions = self.state.terminal_sync(&frame, focused, &*self.fonts);
            }
            if actions.is_empty() && !queued {
                break;
            }
            self.apply(actions, &frame);
            frame = self.render_once();
        }
        self.last = Rc::new(frame);
        self.stale = false;
        self.moved = false;
    }

    fn render_once(&mut self) -> FrameOutput {
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        let now = self.now();
        let viewport = self.viewport;
        self.ui.advance(now);
        self.state.set_slack_room(viewport.width, viewport.height);
        let Self {
            ui, state, fonts, ..
        } = self;
        let settled = ui.settle_with_text(&tokens, &**fonts, |ui| {
            Ok::<_, Infallible>(roger_views::render_view_with(
                state,
                &tokens,
                viewport,
                state.view_mode,
                now as f32,
                ui,
                0,
                &**fonts,
            ))
        });
        match settled {
            Ok(frame) => frame,
            Err(never) => match never {},
        }
    }

    fn apply(&mut self, actions: Vec<UiAction>, frame: &FrameOutput) {
        self.stale |= !actions.is_empty();
        for action in actions {
            let first = self.state.apply_action(action);
            let rest = self.state.take_effects();
            for effect in first.into_iter().chain(rest) {
                self.run_effect(effect, frame);
            }
        }
    }

    fn run_effect(&mut self, effect: BackendEffect, frame: &FrameOutput) {
        match effect {
            BackendEffect::Ui(command) => self.ui.command(command, frame),
            BackendEffect::SavePrefs => {
                if let Err(error) =
                    roger_state::prefs::save_prefs(&self.prefs_dir, &self.state.prefs)
                {
                    tracing::warn!(error = %format!("{error:#}"), "could not save a phone's preferences");
                }
            }
            BackendEffect::Native(action) => self.run_native(action),
            other => {
                if let Some(link) = self.link.as_mut() {
                    link.run(other, &mut self.state);
                }
            }
        }
    }

    fn run_native(&mut self, action: NativeAction) {
        match action {
            NativeAction::OpenExternal(url)
            | NativeAction::SaveAttachment { url, .. }
            | NativeAction::CopyImage { url } => match web_url(&url, &self.public_origin) {
                Some(url) => self.messages.push(ServerMessage::Open { url }),
                None => tracing::warn!("a link the phone may not open was ignored"),
            },
            NativeAction::CopyText(text) => {
                self.clipboard.write_text(&text);
                self.messages.push(ServerMessage::Copy { text });
            }
            _ => {}
        }
    }

    pub(crate) fn take_messages(&mut self) -> Vec<ServerMessage> {
        std::mem::take(&mut self.messages)
    }

    pub(crate) fn input(&mut self, event: InputEvent) {
        // why: file paths from a phone would name files on this machine.
        if matches!(
            event,
            InputEvent::Resize(_)
                | InputEvent::FilesHover { .. }
                | InputEvent::FilesDrop { .. }
                | InputEvent::FilesLeave
                | InputEvent::PageEntered { .. }
                | InputEvent::PageLeft { .. }
        ) {
            return;
        }
        // why: hiding the page must not end what the user is typing, so only the state hears of it.
        if let InputEvent::WindowFocus(visible) = event {
            self.set_visible(visible);
            return;
        }
        self.tick();
        self.state.note_user_activity();
        // why: moves and scrolls come in bursts and add up without a new layout.
        let is_motion = matches!(event, InputEvent::PointerMove(_) | InputEvent::Scroll { .. });
        if self.stale || (self.moved && !is_motion) {
            self.layout();
        }
        self.moved = true;
        self.stale |= !is_motion;
        let frame = Rc::clone(&self.last);
        let now = self.now();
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
                measurer: &*self.fonts,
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

    pub(crate) fn release(&mut self) {
        // why: the pointer leaving ends the hover but not a drag.
        self.ui.cancel_pointer();
        self.input(InputEvent::PointerLeave);
        self.set_visible(false);
        self.messages.clear();
    }

    pub(crate) fn wants_redraw(&self) -> bool {
        self.ui.is_animating()
            || self.ui.is_settling(self.now())
            || self.link.as_ref().is_some_and(Link::has_pending)
    }

    fn status(&self) -> Status {
        let shell = &self.state.features.shell;
        Status {
            connection: format!("{:?}", self.state.connection),
            tab: shell.compact_tab.slug().to_owned(),
            card: self
                .state
                .selected_deck_card()
                .map_or_else(String::new, |card| card.task_id),
            notices: shell.toasts.len(),
        }
    }

    pub(crate) fn look(&mut self) -> Look {
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        Look {
            background: match self.state.view_mode {
                ViewMode::QuickEntry => Color::TRANSPARENT,
                ViewMode::Main => tokens.bg_sidebar,
            },
            caret: self.ui.ime_area(&self.last),
            text_fields: text_fields(&self.last, self.viewport),
            status: self.status(),
            viewport: self.viewport,
            frame: Rc::clone(&self.last),
        }
    }
}

pub(crate) struct Look {
    pub(crate) background: Color,
    pub(crate) caret: Option<Rect>,
    pub(crate) text_fields: Vec<Rect>,
    pub(crate) status: Status,
    pub(crate) viewport: Size,
    pub(crate) frame: Rc<FrameOutput>,
}

impl Look {
    pub(crate) fn paint(&self) -> &PaintList {
        &self.frame.paint_list
    }

    pub(crate) fn surfaces(&self) -> impl Iterator<Item = (&WebSurface, Rect)> {
        self.frame
            .web_surfaces
            .iter()
            .map(|surface| (surface, surface.visible_rect(self.viewport)))
    }
}

impl PartialEq for Look {
    fn eq(&self, other: &Self) -> bool {
        let place = |(surface, visible): (&WebSurface, Rect)| {
            (surface.bounds, visible, surface.corner_radius)
        };
        self.background == other.background
            && self.caret == other.caret
            && self.text_fields == other.text_fields
            && self.status == other.status
            && self.paint() == other.paint()
            && self
                .surfaces()
                .map(|s| (s.0.id.as_str(), place(s)))
                .eq(other.surfaces().map(|s| (s.0.id.as_str(), place(s))))
    }
}

fn text_fields(frame: &FrameOutput, viewport: Size) -> Vec<Rect> {
    let screen = Rect::new(0.0, 0.0, viewport.width, viewport.height);
    let seen = &frame.interaction;
    let shown = |bounds: Rect, clip: Option<Rect>, node: u64| {
        let visible = bounds.intersect(screen).intersect(clip.unwrap_or(screen));
        // why: overlays such as notices span the screen but are mostly see-through.
        let is_covered = seen.layers.iter().any(|layer| {
            layer.span.first > node
                && match layer.kind {
                    LayerKind::Modal => true,
                    LayerKind::Popover => layer.bounds.intersect(visible) == visible,
                    LayerKind::Tooltip | LayerKind::Overlay => false,
                }
        });
        let is_shown = visible.width > 0.0 && visible.height > 0.0 && !is_covered;
        is_shown.then_some(visible)
    };
    let editors = seen.editors.iter().filter_map(|editor| {
        let clip = seen.stop(&editor.id).and_then(|stop| stop.clip);
        shown(editor.viewport, clip, editor.node.0)
    });
    let openers = OPENS_A_TEXT_FIELD
        .iter()
        .filter_map(|id| seen.stop(id))
        .filter_map(|stop| shown(stop.bounds, stop.clip, stop.node.0));
    editors.chain(openers).collect()
}

fn load_prefs(state: &mut AppState, dir: &Path) {
    if let Err(error) = std::fs::create_dir_all(dir) {
        tracing::warn!(%error, "could not create the folder for a phone's preferences");
    }
    match roger_state::prefs::open_prefs(dir) {
        Ok(opened) => state.load_prefs(opened.prefs, true),
        Err(error) => {
            tracing::warn!(error = %format!("{error:#}"), "a phone's preferences are left as they are");
        }
    }
}

fn web_url(raw: &str, origin: &str) -> Option<String> {
    let origin = Url::parse(origin).ok();
    let url = Url::options().base_url(origin.as_ref()).parse(raw).ok()?;
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.into())
}

#[cfg(test)]
mod tests {
    use super::web_url;

    #[test]
    fn only_web_and_mail_links_reach_the_phone() {
        let open = |raw| web_url(raw, "https://phone.test");
        assert_eq!(
            open("/api/files/a.png").as_deref(),
            Some("https://phone.test/api/files/a.png")
        );
        assert_eq!(open("mailto:a@b.test").as_deref(), Some("mailto:a@b.test"));
        for refused in ["javascript:alert(1)", "file:///etc/hosts", "data:text/html,x"] {
            assert_eq!(open(refused), None);
        }
    }
}
