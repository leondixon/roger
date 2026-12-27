mod effects;
mod hub;
mod images;
mod native;
mod prefs;

pub use native::{HeadlessOptions, NativeOptions};

use crate::backend::BackendHandle;
use crate::hot_loader::HotViewEngine;
use crate::input::Input;
use anyhow::Result;
use effects::{Arrival, BackendLink};
use native::{NativeAppEvent, NativeRequest, SessionId};
use roger_core::{
    compute_orbit_scene, CanvasMode, CanvasStyle, Color, CursorKind, FrameOutput, InputEvent,
    KeyCode, Modifiers, PaintCommand, Point, PointerButton, Rect, Role, ShellAction, Size,
    ThemeMode, UiAction, UiCommand, UiTree, ViewMode, QUIET_PACE, ROBOT_TICK_MS,
};
use roger_gpu::{wgpu, GpuDevice, OffscreenRenderer, UiRenderer};
use roger_kit::interaction::cursor_at;
use roger_shell::spelling;
use roger_shell::web::WebHost;
use std::ops::Range;
use roger_shell::{
    configure_macos_window, hide_macos_application, layout_macos_traffic_lights,
    macos_double_click_interval, map_cursor, minimize_macos_window,
    perform_macos_titlebar_double_click, sync_macos_window_appearance, toggle_macos_fullscreen,
    window_attributes, A11yEvent, A11yWindowEvent, AccessKitBridge, WindowConfig, WindowRole,
};
use roger_state::clock::now_ms;
use roger_state::features::shell::KeyContext;
use roger_state::logic::integrations::shortcuts::KeyPress;
use roger_state::{
    AppState, BackendClient, BackendEffect, LinkEvent, WakeCallback,
};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::PhysicalKey;
use winit::window::{Window, WindowAttributes, WindowId};

// why: a pulse needs the whole view laid out again, which is too costly at the display's rate.
const PULSE_INTERVAL: Duration = Duration::from_millis(80);
const STREAM_COALESCE_INTERVAL: Duration = Duration::from_millis(100);
const HOT_CHECK_INTERVAL: Duration = Duration::from_millis(500);
const SYSTEM_CHECK_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug)]
enum AppUserEvent {
    Wake,
    ImageReady,
    Native(NativeAppEvent),
    Accessibility(A11yEvent),
}

impl From<A11yEvent> for AppUserEvent {
    fn from(event: A11yEvent) -> Self {
        Self::Accessibility(event)
    }
}

pub struct GuiLaunchOptions {
    pub state: AppState,
    pub tokens: TokenStore,
    pub views: HotViewEngine,
    pub live_client: Option<BackendClient>,
    pub backend: Option<Rc<BackendHandle>>,
    pub read_only: bool,
    pub fps_override: Option<f32>,
}

pub fn frame_interval_for_refresh(
    override_hz: Option<f32>,
    monitor_millihertz: Option<u32>,
) -> Duration {
    if let Some(hz) = override_hz.filter(|h| h.is_finite() && *h > 0.0) {
        let clamped = hz.clamp(15.0, 500.0);
        return Duration::from_secs_f64(1.0 / f64::from(clamped));
    }
    if let Some(mhz) = monitor_millihertz.filter(|&m| m > 0) {
        let clamped = mhz.clamp(30_000, 360_000);
        return Duration::from_nanos(1_000_000_000_000u64 / u64::from(clamped));
    }
    Duration::from_nanos(16_666_667)
}

fn utc_offset_minutes(now_ms: i64) -> i32 {
    let seconds: libc::time_t = now_ms / 1000;
    // SAFETY: both pointers are to values that outlive the call, and a zeroed `tm` is valid.
    let offset = unsafe {
        let mut local: libc::tm = std::mem::zeroed();
        libc::localtime_r(&seconds, &mut local);
        local.tm_gmtoff
    };
    (offset / 60) as i32
}

struct WindowRenderState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    gpu: GpuDevice,
    renderer: UiRenderer,
    accessibility: AccessKitBridge,
}

/// why: stands in for the window of a headless app.
struct Offscreen {
    viewport: Size,
    scale: f32,
    bench_frames: bool,
    warmed_up: bool,
    renderer: OffscreenRenderer,
}

struct Correction {
    id: String,
    text: String,
    word: Range<usize>,
    guesses: Vec<String>,
}

struct RogerAppHandler {
    id: SessionId,
    correction: Option<Correction>,
    is_quick_entry: bool,
    native_requests: Vec<NativeRequest>,
    web: Option<WebHost>,
    page_to_enter: Option<String>,
    page_with_keyboard: Option<String>,
    zoom: f32,
    proxy: EventLoopProxy<AppUserEvent>,
    state: AppState,
    tokens: TokenStore,
    fonts: FontEngine,
    views: HotViewEngine,
    input: Input,
    last_frame: FrameOutput,
    last_viewport: Size,
    last_cursor: CursorKind,
    layout_dirty: bool,
    redraw_needed: bool,
    titlebar_drag_origin: Option<Point>,
    last_titlebar_click: Option<(Instant, Point)>,
    last_dark_mode: bool,
    started_at: Instant,
    orbit_time_sec: f32,
    orbit_flow: f32,
    orbit_pointer: [f32; 2],
    orbit_parallax: [f32; 2],
    last_anim_tick: Instant,
    next_anim_frame: Instant,
    next_pulse_frame: Instant,
    stream_dirty: bool,
    next_stream_draw: Instant,
    window_focused: bool,
    window_occluded: bool,
    frame_interval: Duration,
    fps_override: Option<f32>,
    last_orbit_planet_pos: Vec<(i32, i32)>,
    last_hot_check: Instant,
    last_layout_ms: f64,
    first_picture_ms: Option<f64>,
    window_state: Option<WindowRenderState>,
    offscreen: Option<Offscreen>,
    last_system_check: Option<Instant>,
    live_client: Option<BackendClient>,
    link: Option<BackendLink>,
    backend: Option<Rc<BackendHandle>>,
    failed_images: images::Failures,
}

impl RogerAppHandler {
    fn new(id: SessionId, opts: GuiLaunchOptions, proxy: EventLoopProxy<AppUserEvent>) -> Self {
        let wake: WakeCallback = {
            let proxy = proxy.clone();
            Arc::new(move || {
                let _ = proxy.send_event(AppUserEvent::Wake);
            })
        };
        let mut state = opts.state;
        state.read_only = opts.read_only;
        state.native.window_focused = true;
        let live_client = opts
            .live_client
            .map(|client| client.with_read_only(opts.read_only));
        let link = live_client.clone().and_then(|client| {
            BackendLink::open(client, Arc::clone(&wake))
                .inspect_err(|error| {
                    state.load_failed(&error.to_string());
                })
                .ok()
        });
        if link.is_some() {
            state.begin_load();
        }

        if let Some(backend) = &opts.backend {
            backend.wake_with(Arc::clone(&wake));
        }

        let last_dark_mode = matches!(state.theme, ThemeMode::Dark);
        Self {
            id,
            correction: None,
            is_quick_entry: false,
            native_requests: Vec::new(),
            web: None,
            page_to_enter: None,
            page_with_keyboard: None,
            zoom: 1.0,
            proxy,
            state,
            tokens: opts.tokens,
            fonts: FontEngine::new(),
            views: opts.views,
            input: Input::new(),
            last_frame: FrameOutput::default(),
            last_viewport: Size::new(0.0, 0.0),
            last_cursor: CursorKind::Default,
            layout_dirty: true,
            redraw_needed: true,
            titlebar_drag_origin: None,
            last_titlebar_click: None,
            last_dark_mode,
            started_at: Instant::now(),
            orbit_time_sec: 0.0,
            orbit_flow: 1.0,
            orbit_pointer: [0.0, 0.0],
            orbit_parallax: [0.0, 0.0],
            last_anim_tick: Instant::now(),
            next_anim_frame: Instant::now(),
            next_pulse_frame: Instant::now(),
            stream_dirty: false,
            next_stream_draw: Instant::now(),
            window_focused: true,
            window_occluded: false,
            frame_interval: frame_interval_for_refresh(opts.fps_override, None),
            fps_override: opts.fps_override,
            last_orbit_planet_pos: Vec::new(),
            last_hot_check: Instant::now(),
            last_layout_ms: 0.0,
            first_picture_ms: None,
            window_state: None,
            offscreen: None,
            last_system_check: None,
            live_client,
            link,
            backend: opts.backend,
            failed_images: images::Failures::default(),
        }
    }

    fn orbit_is_animating(&self) -> bool {
        orbit_moves(
            self.state.view_mode == ViewMode::Main
                && self.state.canvas_mode == CanvasMode::Orbit25
                && !self.state.prefs.plain_view,
            self.input.ui.motion.reduced,
            self.window_focused && !self.window_occluded,
        )
    }

    fn has_visible_spinner(&self) -> bool {
        self.last_frame.paint_list.commands.iter().any(|cmd| {
            matches!(
                cmd,
                PaintCommand::Icon {
                    icon: roger_core::IconKind::Loader2,
                    color,
                    ..
                } if color.a > 0.0
            )
        })
    }

    fn spinner_is_animating(&self) -> bool {
        orbit_moves(
            self.has_visible_spinner(),
            self.input.ui.motion.reduced,
            self.window_focused && !self.window_occluded,
        )
    }

    fn has_visible_hit_id(&self, id: &str) -> bool {
        self.last_frame
            .hit_regions
            .iter()
            .any(|r| r.test_id.as_deref() == Some(id))
    }

    fn task_visible_on_screen(&self, task_id: &str) -> bool {
        if self.state.inspector_open() {
            return self.state.inspector_task_id.as_deref() == Some(task_id)
                && self.state.inspector_tab == roger_core::InspectorTab::Activity;
        }
        if self.state.canvas_mode == CanvasMode::Orbit25 || !self.state.threads_dock_expanded {
            return true;
        }
        let row_id = format!("task-row-{task_id}");
        self.has_visible_hit_id(&row_id)
    }

    fn has_live_pulse(&self) -> bool {
        if self.state.inspector_open() {
            if self.state.inspector_tab != roger_core::InspectorTab::Activity {
                return false;
            }
            if let Some(id) = self.state.inspector_task_id.as_deref() {
                if self
                    .state
                    .task_by_id(id)
                    .is_some_and(|t| t.status.is_live() || t.merge_queued || t.merge_in_progress)
                {
                    return true;
                }
                if self
                    .state
                    .features
                    .inspector
                    .summaries
                    .get(id)
                    .is_some_and(|s| s.steps.iter().any(|step| step.status == "in_progress"))
                {
                    return true;
                }
            }
            return false;
        }
        if self.state.is_roger_replying() {
            return true;
        }
        let has_live = self
            .state
            .tasks
            .iter()
            .any(|t| t.status.is_live() || t.merge_queued || t.merge_in_progress);
        if !has_live {
            return false;
        }
        if !self.state.threads_dock_expanded || self.state.canvas_mode == CanvasMode::Orbit25 {
            return true;
        }
        self.state.tasks.iter().any(|t| {
            (t.status.is_live() || t.merge_queued || t.merge_in_progress)
                && self.has_visible_hit_id(&format!("task-row-{}", t.id))
        })
    }

    fn pulse_is_animating(&self) -> bool {
        orbit_moves(
            self.has_live_pulse(),
            self.input.ui.motion.reduced,
            self.window_focused && !self.window_occluded,
        )
    }

    fn is_animating(&self) -> bool {
        self.orbit_is_animating() || self.spinner_is_animating()
    }

    fn advance_spinners_in_place(&mut self) {
        let angle = if self.input.ui.motion.reduced {
            0.0
        } else {
            self.started_at.elapsed().as_secs_f32().rem_euclid(1.0) * std::f32::consts::TAU
        };
        for cmd in &mut self.last_frame.paint_list.commands {
            if let PaintCommand::Icon {
                icon: roger_core::IconKind::Loader2,
                rotation,
                ..
            } = cmd
            {
                *rotation = angle;
            }
        }
    }

    fn pointing_at_bot(&self) -> bool {
        orbit_slows_for_hover(
            self.input.ui.focus.hovered_test_id.as_deref(),
            self.input.ui.hovered_dock_task(),
            |task_id| self.state.canvas_tracks_thread(task_id),
        )
    }

    fn refresh_frame_interval(&mut self) {
        let mhz = self
            .window_state
            .as_ref()
            .and_then(|ws| ws.window.current_monitor())
            .and_then(|m| m.refresh_rate_millihertz());
        self.frame_interval = frame_interval_for_refresh(self.fps_override, mhz);
    }

    fn mark_dirty(&mut self) {
        self.layout_dirty = true;
        self.redraw_needed = true;
        if let Some(ws) = &self.window_state {
            ws.window.request_redraw();
        }
    }

    fn sync_window_theme(&mut self) {
        let dark_mode = matches!(self.state.theme, ThemeMode::Dark);
        if dark_mode != self.last_dark_mode {
            self.last_dark_mode = dark_mode;
            if let Some(ws) = &self.window_state {
                sync_macos_window_appearance(&ws.window, dark_mode);
            }
        }
    }

    fn dev_backend(&self) -> Option<&BackendHandle> {
        self.backend.as_deref().filter(|backend| backend.is_dev())
    }

    fn next_tick_in(&self) -> Option<Duration> {
        // why: `drain_live_events` never moves this window's clock, so it would wake for nothing.
        if self.is_quick_entry {
            return None;
        }
        let wait_ms = self.state.next_tick_in()?;
        Some(Duration::from_millis(wait_ms.max(0).unsigned_abs()))
    }

    fn drain_live_events(&mut self) -> bool {
        if self.is_quick_entry {
            return false;
        }
        let window_size = self.window_state.as_ref().map(|ws| {
            let window = &ws.window;
            let size = window.inner_size().to_logical::<f32>(window.scale_factor());
            Size::new(size.width, size.height)
        });
        let offscreen_size = self.offscreen.as_ref().map(|offscreen| offscreen.viewport);
        if let Some(size) = window_size.or(offscreen_size) {
            self.state.set_slack_room(size.width, size.height);
        }
        let mut dirty = self.state.tick(now_ms());
        let backend = self.backend.as_deref();
        self.state
            .send_error_reports(|| backend.map(BackendHandle::log_lines).unwrap_or_default());
        while let Some(arrival) = self.link.as_mut().and_then(BackendLink::try_next) {
            let event = match &arrival {
                Arrival::Link(link) => match link.as_ref() {
                    LinkEvent::Server(event) => Some(event),
                    _ => None,
                },
                Arrival::Answer(_) => None,
            };
            let coalesce_task_id = match event {
                Some(roger_protocol::ServerEvent::OrchestratorEvent(
                    roger_protocol::OrchEvent::TaskProgress { task_id, .. },
                )) => Some(task_id.clone()),
                Some(roger_protocol::ServerEvent::OrchestratorEvent(
                    roger_protocol::OrchEvent::TaskUpdated { task },
                )) => {
                    let minor = self.state.task_by_id(&task.id).is_some_and(|prev| {
                        prev.status == task.status
                            && prev.title == task.title
                            && prev.project_id == task.project_id
                            && prev.merge_queued == task.merge_queued
                            && prev.merge_in_progress == task.merge_in_progress
                            && prev.error == task.error
                            && prev.blocked_by == task.blocked_by
                            && prev.queued_messages.len() == task.queued_messages.len()
                            && prev.autonomy_mode == task.autonomy_mode
                    });
                    minor.then(|| task.id.clone())
                }
                _ => None,
            };
            if let Some(notification) = event.and_then(|event| self.state.notification_for(event)) {
                self.native_requests
                    .push(NativeRequest::Notify(notification));
            }
            if let Some(link) = &mut self.link {
                link.apply(arrival, &mut self.state);
            }
            if let Some(task_id) = coalesce_task_id {
                if self.task_visible_on_screen(&task_id) {
                    self.stream_dirty = true;
                }
            } else {
                dirty = true;
            }
        }
        dirty |= self.run_waiting_effects();
        if dirty {
            self.stream_dirty = false;
            self.sync_window_theme();
            self.layout_dirty = true;
            self.redraw_needed = true;
        }
        dirty
    }

    fn check_hot_reload_now(&mut self) {
        self.last_hot_check -= HOT_CHECK_INTERVAL;
    }

    /// why: the app fixes the window's look, so the window is not told when the system's changes.
    fn sync_with_system(&mut self, event_loop: &ActiveEventLoop) {
        if self
            .last_system_check
            .is_some_and(|last| last.elapsed() < SYSTEM_CHECK_INTERVAL)
        {
            return;
        }
        self.last_system_check = Some(Instant::now());
        self.state.utc_offset_minutes = utc_offset_minutes(now_ms());
        let theme = match event_loop.system_theme() {
            Some(winit::window::Theme::Light) => ThemeMode::Light,
            Some(winit::window::Theme::Dark) => ThemeMode::Dark,
            None => return,
        };
        let before = self.state.theme;
        self.state.set_system_theme(theme);
        if self.state.theme != before {
            self.sync_window_theme();
            self.mark_dirty();
        }
    }

    fn run_waiting_effects(&mut self) -> bool {
        let effects = self.state.take_effects();
        let has_effects = !effects.is_empty();
        for effect in effects {
            self.perform(effect);
        }
        has_effects
    }

    fn check_hot_reload(&mut self) -> bool {
        if self.last_hot_check.elapsed() < HOT_CHECK_INTERVAL {
            return false;
        }
        self.last_hot_check = Instant::now();
        let mut changed = false;
        match self.tokens.reload_if_changed() {
            Ok(true) => {
                self.state
                    .set_success_toast(format!("Hot-reloaded tokens (v{})", self.tokens.generation()));
                changed = true;
            }
            Ok(false) => {}
            Err(err) => {
                self.state.set_error_toast_no_autofix(err.to_string());
                changed = true;
            }
        }
        match self.views.reload_if_changed() {
            Ok(true) => {
                self.state.note_views_reloaded();
                let mut status = self.state.dev_backend_status.clone();
                if self.dev_backend().is_none()
                    && (status.enabled || status.state != roger_core::DevBackendState::Clean)
                {
                    status.state = roger_core::DevBackendState::Clean;
                    status.changed_files.clear();
                    status.error = None;
                    status.last_reloaded_at = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .ok()
                        .map(|d| d.as_secs());
                    self.state.set_dev_backend_status(status);
                }
                self.state.set_success_toast(format!(
                    "Hot-reloaded roger-views dylib (v{})",
                    self.views.generation()
                ));
                changed = true;
            }
            Ok(false) => {}
            Err(err) => {
                let msg = err.to_string();
                if self.dev_backend().is_none() {
                    let mut status = self.state.dev_backend_status.clone();
                    status.enabled = true;
                    status.state = roger_core::DevBackendState::Error;
                    status.error = Some(msg.clone());
                    self.state.set_dev_backend_status(status);
                }
                self.state.set_error_toast_no_autofix(msg);
                changed = true;
            }
        }
        if changed {
            self.layout_dirty = true;
            self.redraw_needed = true;
        }
        changed
    }

    fn dispatch_action(&mut self, action: UiAction) {
        if self.is_quick_entry {
            if let Some(request) = native::quick_entry_request(&action, &self.state) {
                self.native_requests.push(request);
                return;
            }
        }
        let was_inspector_open = self.state.inspector_open();
        self.state.tick(now_ms());
        if let Some(effect) = self.state.apply_action(action) {
            self.perform(effect);
        }
        if was_inspector_open && !self.state.inspector_open() && self.state.connection.is_live() {
            roger_text::clear_caches();
            roger_views::clear_caches();
            release_malloc_pressure();
        }
        if let Some(message) = self.state.take_quick_submission() {
            self.native_requests
                .push(NativeRequest::SubmitQuickEntry(message));
        }
        self.run_waiting_effects();
        self.sync_window_theme();
        self.layout_dirty = true;
        self.redraw_needed = true;
    }

    fn perform(&mut self, effect: BackendEffect) {
        match effect {
            BackendEffect::ReloadTokens => {
                match self.tokens.force_reload() {
                    Ok(_) => {
                        self.state.set_success_toast(format!(
                            "Tokens reloaded (v{})",
                            self.tokens.generation()
                        ));
                    }
                    Err(err) => {
                        self.state.set_error_toast_no_autofix(err.to_string());
                    }
                }
                self.state.bump_rev();
            }
            BackendEffect::ReloadViews => {
                match self.views.force_reload() {
                    Ok(_) => {
                        let mut status = self.state.dev_backend_status.clone();
                        if self.dev_backend().is_none()
                            && (status.enabled
                                || status.state != roger_core::DevBackendState::Clean)
                        {
                            status.state = roger_core::DevBackendState::Clean;
                            status.changed_files.clear();
                            status.error = None;
                            status.last_reloaded_at = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .ok()
                                .map(|d| d.as_secs());
                            self.state.set_dev_backend_status(status);
                        }
                        self.state.set_success_toast(format!(
                            "Views reloaded (v{})",
                            self.views.generation()
                        ));
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        if self.dev_backend().is_none() {
                            let mut status = self.state.dev_backend_status.clone();
                            status.enabled = true;
                            status.state = roger_core::DevBackendState::Error;
                            status.error = Some(msg.clone());
                            self.state.set_dev_backend_status(status);
                        }
                        self.state.set_error_toast_no_autofix(msg);
                    }
                }
                self.state.bump_rev();
            }
            BackendEffect::ReloadDevBackend if self.dev_backend().is_some() => {
                let target = self.state.dev_backend_status.target;
                self.dev_backend().inspect(|backend| backend.reload_dev(target));
            }
            BackendEffect::ReloadDevBackend => {
                match self.views.force_reload() {
                    Ok(_) => {
                        let mut status = self.state.dev_backend_status.clone();
                        status.state = roger_core::DevBackendState::Clean;
                        status.changed_files.clear();
                        status.error = None;
                        status.last_reloaded_at = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .ok()
                            .map(|d| d.as_secs());
                        self.state
                            .apply_dev_backend_reload_result(true, None, 0, Some(status));
                    }
                    Err(err) => {
                        let msg = err.to_string();
                        let mut status = self.state.dev_backend_status.clone();
                        status.enabled = true;
                        status.state = roger_core::DevBackendState::Error;
                        status.error = Some(msg.clone());
                        self.state.apply_dev_backend_reload_result(
                            false,
                            Some(msg),
                            0,
                            Some(status),
                        );
                    }
                }
                self.state.bump_rev();
            }
            BackendEffect::ToggleQuickEntry => {
                self.state.view_mode = match self.state.view_mode {
                    ViewMode::Main => ViewMode::QuickEntry,
                    ViewMode::QuickEntry => ViewMode::Main,
                };
                self.state.bump_rev();
                self.native_requests.push(NativeRequest::ToggleQuickEntry);
            }
            BackendEffect::Ui(command) => self.input.ui.command(command, &self.last_frame),
            BackendEffect::Native(action) => {
                self.native_requests.push(NativeRequest::Action(action));
            }
            BackendEffect::SavePrefs => self.native_requests.push(NativeRequest::SavePrefs),
            BackendEffect::Hub(effect) => self.native_requests.push(NativeRequest::Hub(effect)),
            effect => match &mut self.link {
                Some(link) => link.run(effect, &mut self.state),
                None => self
                    .state
                    .set_error_toast_no_autofix("Not sent: Roger isn't connected to its backend"),
            },
        }
    }

    fn shortcut_action(&self, press: &KeyEvent) -> Option<UiAction> {
        if self.is_quick_entry || self.input.ui.is_composing() {
            return None;
        }
        let PhysicalKey::Code(code) = press.physical_key else {
            return None;
        };
        let code = format!("{code:?}");
        let modifiers = self.input.modifiers();
        let focused = self.input.ui.focus.focused_test_id.as_deref();
        let context = KeyContext {
            held: press.repeat || self.input.ui.is_settling(self.input.now()),
            ..KeyContext::new(&self.last_frame, focused)
        };
        let press = KeyPress {
            code: &code,
            key: press.logical_key.to_text().unwrap_or_default(),
            meta: modifiers.cmd,
            ctrl: modifiers.ctrl,
            alt: modifiers.alt,
            shift: modifiers.shift,
        };
        self.state.key_action(&press, context)
    }

    fn has_dismissible_overlay(&self) -> bool {
        self.state.has_shell_dialog()
            || self.state.settings_open
            || self.state.setup_open
            || self.state.inspector_task_id.is_some()
            || self.state.linear_pane_open
            || self.state.perf_popover_open
            || self.state.slack_panel_open
            || self.state.repo_popover_open
            || self.state.action_in_repo_menu_open
            || self.state.audit_target_repo_menu_open
            || self.state.archived_chats_popover_open
            || self.state.side_chat_model_picker_open
    }

    fn advance_orbit_in_place(&mut self, time_sec: f32) -> bool {
        let mut orbit_info = None;
        for cmd in &mut self.last_frame.paint_list.commands {
            if let PaintCommand::Orbit25 {
                bounds,
                time_sec: ref mut cmd_time,
                scene,
                ..
            } = cmd
            {
                *cmd_time = time_sec;
                scene.parallax = self.orbit_parallax;
                scene.beat_tick = wall_beat_tick(now_ms());
                orbit_info = Some((*bounds, scene.clone()));
                break;
            }
        }
        let Some((bounds, scene_params)) = orbit_info else {
            return true;
        };

        let local_bounds = Rect::new(0.0, 0.0, bounds.width, bounds.height);
        let orbit = compute_orbit_scene(local_bounds, time_sec, &scene_params);
        let stage_w = bounds.width;
        let stage_h = bounds.height;
        let visible_planets = orbit.planets.len();

        let mut moved_label = self.last_orbit_planet_pos.len() != visible_planets;
        if !moved_label {
            for (idx, p) in orbit.planets.iter().enumerate().take(visible_planets) {
                let pos = (p.x.round() as i32, p.y.round() as i32);
                if self.last_orbit_planet_pos[idx] != pos {
                    moved_label = true;
                    break;
                }
            }
        }
        self.last_orbit_planet_pos.clear();
        for p in orbit.planets.iter().take(visible_planets) {
            self.last_orbit_planet_pos
                .push((p.x.round() as i32, p.y.round() as i32));
        }

        if moved_label || self.pointing_at_bot() {
            return true;
        }

        for region in &mut self.last_frame.hit_regions {
            let Some(tid) = region.test_id.as_deref() else {
                continue;
            };
            if let Some(rest) = tid.strip_prefix("orbit-planet-") {
                if let Ok(idx) = rest.parse::<usize>() {
                    if let Some(p) = orbit.planets.get(idx) {
                        let hit_size = (p.radius_px * 2.0 + 8.0).max(28.0);
                        let hx =
                            (p.x - hit_size * 0.5).clamp(4.0, (stage_w - hit_size - 4.0).max(4.0));
                        let hy =
                            (p.y - hit_size * 0.5).clamp(4.0, (stage_h - hit_size - 4.0).max(4.0));
                        region.bounds =
                            Rect::new(bounds.x + hx, bounds.y + hy, hit_size, hit_size);
                    }
                }
            }
        }
        false
    }

    fn layout_now(&mut self, time_sec: f32) -> bool {
        let layout_start = Instant::now();
        self.check_live_spelling();
        // why: focus moving during layout can change the state, which then needs one more pass.
        for _ in 0..3 {
            let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
            self.input.ui.advance(self.input.now());
            let (views, state, fonts, viewport) =
                (&self.views, &self.state, &self.fonts, self.last_viewport);
            let settled = self.input.ui.settle_with_text(&tokens, fonts, |ui| {
                views.render_hot(state, &tokens, viewport, state.view_mode, time_sec, ui, fonts)
            });
            match settled {
                Ok(frame) => self.last_frame = frame,
                Err(err) => {
                    tracing::error!("view render error: {err}");
                    return false;
                }
            }
            self.layout_dirty = false;
            self.check_spelling();
            let quick_entry = self.state.view_mode == ViewMode::QuickEntry;
            if quick_entry && self.input.ui.focus.focused_test_id.is_none() {
                let id = "launcher-input".to_string();
                self.input
                    .ui
                    .command(UiCommand::Focus { id }, &self.last_frame);
                self.layout_dirty = true;
            }
            let focused = self.input.ui.focus.focused_test_id.as_deref();
            let terminals = self
                .state
                .terminal_sync(&self.last_frame, focused, &self.fonts);
            for action in self.input.ui.take_actions().into_iter().chain(terminals) {
                self.dispatch_action(action);
            }
            if !self.layout_dirty {
                break;
            }
        }
        if self.orbit_is_animating() {
            let _ = self.advance_orbit_in_place(time_sec);
        }
        if self.has_visible_spinner() {
            self.advance_spinners_in_place();
        }
        self.report_inline_errors();
        self.sync_cursor();
        if let Some(ws) = &mut self.window_state {
            self.input.sync_ime(&ws.window, &self.last_frame, self.zoom);
            ws.accessibility
                .update(
                    &self.last_frame,
                    ws.window.scale_factor() * f64::from(self.zoom),
                    &self.fonts,
                );
        }
        self.last_layout_ms = layout_start.elapsed().as_secs_f64() * 1000.0;
        if self.first_picture_ms.is_none()
            && self.state.first_load().is_none()
            && !self.last_frame.paint_list.commands.is_empty()
        {
            self.first_picture_ms = Some(self.started_at.elapsed().as_secs_f64() * 1000.0);
        }
        true
    }

    fn check_live_spelling(&mut self) {
        let pending: Vec<(String, String)> = self
            .input
            .ui
            .unchecked_live_spelling(&self.last_frame)
            .into_iter()
            .map(|(id, text)| (id, text.to_string()))
            .collect();
        for (id, text) in pending {
            let found = spelling::misspelled(&text);
            self.input.ui.set_misspelled(&id, &text, found);
        }
    }

    fn check_spelling(&mut self) {
        for (id, text) in self.input.ui.unchecked_spelling(&self.last_frame) {
            let found = spelling::misspelled(text);
            self.layout_dirty |= !found.is_empty();
            let (id, text) = (id.to_string(), text.to_string());
            self.input.ui.set_misspelled(&id, &text, found);
        }
    }

    fn report_failed_images(&mut self) {
        let failed = std::mem::take(&mut *self.failed_images.lock().expect("no holder can panic"));
        for source in failed {
            self.state.report_media_failure(&source);
        }
    }

    fn report_inline_errors(&mut self) {
        if !self.state.dev_backend_status.enabled {
            return;
        }
        let alerts = inline_errors(&self.last_frame.ui_tree);
        self.state.report_alerts(alerts);
    }

    fn sync_cursor(&mut self) {
        let cursor = cursor_at(&self.last_frame, self.input.pointer());
        if cursor != self.last_cursor {
            self.last_cursor = cursor;
            if let Some(ws) = &self.window_state {
                ws.window.set_cursor(map_cursor(cursor));
            }
        }
    }

    fn send_input(&mut self, event: InputEvent) -> bool {
        if matches!(
            event,
            InputEvent::PointerMove(_)
                | InputEvent::PointerDown { .. }
                | InputEvent::PointerUp { .. }
                | InputEvent::Scroll { .. }
                | InputEvent::KeyDown { .. }
                | InputEvent::TextInput(_)
                | InputEvent::Ime(_)
        ) {
            if self.state.now_ms == 0 {
                self.state.tick(now_ms());
            }
            self.state.note_user_activity();
        }
        if let InputEvent::PointerMove(at) = event {
            if self.last_viewport.width > 0.0 && self.last_viewport.height > 0.0 {
                let nx = ((at.x / self.last_viewport.width) * 2.0 - 1.0).clamp(-1.0, 1.0);
                let ny = ((at.y / self.last_viewport.height) * 2.0 - 1.0).clamp(-1.0, 1.0);
                self.orbit_pointer = [nx, ny];
            }
        }
        let moving = matches!(event, InputEvent::PointerMove(_) | InputEvent::Scroll { .. });
        if self.layout_dirty && !moving && self.last_viewport.width > 0.0 {
            // why: a click or key must act on what the previous one led to, even when both
            // arrive before the next repaint.
            self.layout_now(self.view_time());
        }
        let route = self.input.terminal_route(&self.state, &event, &self.last_frame);
        if let Some(route) = route.as_ref().filter(|route| !route.toolkit) {
            for action in route.actions.clone() {
                self.dispatch_action(action);
            }
            self.mark_dirty();
            return route.handled;
        }
        let was_hovered = self.input.ui.focus.hovered_test_id.clone();
        let mut response = self.input.handle(&event, &self.last_frame, &self.fonts);
        if let Some(route) = route {
            response.actions.extend(route.actions);
            response.handled |= route.handled;
        }
        self.report_clipboard_problem();
        for action in response.actions {
            self.dispatch_action(action);
        }
        let focus = &self.input.ui.focus;
        let holds = self.state.hover_actions(
            focus.hovered_test_id.as_deref(),
            focus.focused_test_id.as_deref(),
        );
        for action in holds {
            self.dispatch_action(action);
        }
        let plain = |id: Option<&str>| {
            matches!(
                id,
                None | Some("orbit-ambient") | Some("orchestrator-stage") | Some("roger-window")
            )
        };
        let hovered = self.input.ui.focus.hovered_test_id.as_deref();
        let hover_shows =
            response.hover_changed && !(plain(was_hovered.as_deref()) && plain(hovered));
        if response.repaint && !self.layout_dirty && !hover_shows {
            let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
            self.input
                .ui
                .repaint_selection(&mut self.last_frame, &tokens, &self.fonts);
            self.redraw_needed = true;
            if let Some(ws) = &self.window_state {
                ws.window.request_redraw();
            }
        } else if response.handled || hover_shows {
            self.mark_dirty();
        }
        self.sync_page_focus();
        response.handled
    }

    fn view_time(&self) -> f32 {
        // why: a paused orbit must stay where it stopped, not jump to the wall clock.
        if self.state.view_mode == ViewMode::Main {
            self.orbit_time_sec
        } else {
            self.started_at.elapsed().as_secs_f32()
        }
    }

    fn render_now(&mut self) {
        let orbit_animating = self.orbit_is_animating();
        let spinner_animating = self.spinner_is_animating();
        let (viewport, scale) = if let Some(offscreen) = &self.offscreen {
            (offscreen.viewport, offscreen.scale)
        } else {
            let Some(ws) = &mut self.window_state else {
                return;
            };
            let scale = ws.window.scale_factor() as f32 * self.zoom;
            let phys = ws.window.inner_size();
            if phys.width == 0 || phys.height == 0 {
                return;
            }
            if phys.width != ws.surface_config.width || phys.height != ws.surface_config.height {
                ws.surface_config.width = phys.width;
                ws.surface_config.height = phys.height;
                ws.surface.configure(&ws.gpu.device, &ws.surface_config);
                self.layout_dirty = true;
            }
            let viewport = Size::new(phys.width as f32 / scale, phys.height as f32 / scale);
            (viewport, scale)
        };
        if viewport != self.last_viewport {
            self.last_viewport = viewport;
            self.layout_dirty = true;
        }
        let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_anim_tick)
            .as_secs_f32()
            .min(0.05);
        self.last_anim_tick = now;
        if orbit_animating {
            let pace = if self.state.canvas_style == CanvasStyle::Orbit25Light {
                QUIET_PACE
            } else {
                1.0
            };
            let target_flow = if self.pointing_at_bot() { 0.15 } else { pace };
            self.orbit_flow += (target_flow - self.orbit_flow) * (dt * 6.0).min(1.0);
            self.orbit_time_sec += dt * self.orbit_flow;
            let follow = (dt * 1.2).min(1.0);
            self.orbit_parallax[0] += (self.orbit_pointer[0] - self.orbit_parallax[0]) * follow;
            self.orbit_parallax[1] += (self.orbit_pointer[1] - self.orbit_parallax[1]) * follow;
            self.state.features.canvas.orbit_parallax = self.orbit_parallax;
        } else if self.input.ui.motion.reduced {
            self.orbit_parallax = [0.0, 0.0];
            self.state.features.canvas.orbit_parallax = [0.0, 0.0];
        }
        let time_sec = self.view_time();

        if orbit_animating
            && !self.layout_dirty
            && !self.last_frame.paint_list.commands.is_empty()
            && self.advance_orbit_in_place(time_sec)
        {
            self.layout_dirty = true;
        }

        if self.layout_dirty || self.last_frame.paint_list.commands.is_empty() {
            if !self.layout_now(time_sec) {
                return;
            }
        } else {
            self.input.ui.advance(self.input.now());
            self.input.ui.blink(&mut self.last_frame, &tokens);
            if spinner_animating {
                self.advance_spinners_in_place();
            }
        }

        if self.measure_offscreen_lightbox() {
            self.layout_now(time_sec);
        }

        // why: nobody sees a headless frame, so its pixels are only drawn for a shot.
        self.redraw_needed &= self.offscreen.is_none();
        self.sync_web_surfaces();
        let Some(ws) = &mut self.window_state else {
            return;
        };
        let output = match ws.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                ws.surface.configure(&ws.gpu.device, &ws.surface_config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                // why: asking again before the window can be seen would keep a core busy.
                self.redraw_needed = false;
                return;
            }
            _ => return,
        };
        let view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let clear = match self.state.view_mode {
            ViewMode::QuickEntry => Color::TRANSPARENT,
            ViewMode::Main => tokens.bg_sidebar,
        };
        ws.renderer.render_to_view(
            &ws.gpu.device,
            &ws.gpu.queue,
            &view,
            ws.surface_config.format,
            ws.surface_config.width,
            ws.surface_config.height,
            scale,
            clear,
            &self.last_frame.paint_list,
            &self.fonts,
        );
        ws.gpu.queue.present(output);
        self.redraw_needed = false;
        let measured =
            images::lightbox_measurement(&self.state, viewport, ws.renderer.images_mut());
        if let Some(action) = measured {
            self.dispatch_action(action);
            self.mark_dirty();
        }
    }

    // why: a headless app draws no frames, so the image is loaded here to learn its size.
    fn measure_offscreen_lightbox(&mut self) -> bool {
        let Some(offscreen) = &mut self.offscreen else {
            return false;
        };
        if self.state.features.shell.lightbox.is_none() && self.state.shown_image_source().is_none()
        {
            return false;
        }
        let renderer = &mut offscreen.renderer;
        if let Err(error) =
            renderer.load_images(&self.last_frame.paint_list, &self.fonts, self.last_viewport)
        {
            tracing::error!("failed to load images: {error:#}");
            return false;
        }
        let measured = images::lightbox_measurement(
            &self.state,
            self.last_viewport,
            renderer.images_mut(),
        );
        let Some(action) = measured else {
            return false;
        };
        self.dispatch_action(action);
        true
    }

    fn open_window(
        &mut self,
        event_loop: &ActiveEventLoop,
        place: impl FnOnce(WindowAttributes) -> WindowAttributes,
    ) {
        if self.window_state.is_some() {
            return;
        }
        let dark_mode = matches!(self.state.theme, roger_core::ThemeMode::Dark);
        let role = WindowRole::from(self.state.view_mode);
        let config = match role {
            WindowRole::Main => WindowConfig::main_default(dark_mode),
            WindowRole::QuickEntry => WindowConfig::quick_entry_default(dark_mode),
        };
        let attrs = place(window_attributes(&config));
        let is_visible = attrs.visible;
        // why: the accessibility adapter must be attached before the window is shown.
        let attrs = attrs.with_visible(false);
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                tracing::error!("failed to create window: {err}");
                event_loop.exit();
                return;
            }
        };
        let _ = configure_macos_window(&window, &config);
        let accessibility = AccessKitBridge::new(event_loop, &window, self.proxy.clone());
        window.set_visible(is_visible);
        self.input.refresh_preferences();
        let instance = GpuDevice::create_instance();
        let surface = match instance.create_surface(Arc::clone(&window)) {
            Ok(s) => s,
            Err(err) => {
                tracing::error!("failed to create wgpu surface: {err}");
                event_loop.exit();
                return;
            }
        };
        let gpu = match GpuDevice::new_for_surface(instance, &surface) {
            Ok(g) => g,
            Err(err) => {
                tracing::error!("failed to initialize GPU device: {err}");
                event_loop.exit();
                return;
            }
        };
        let caps = surface.get_capabilities(&gpu.adapter);
        // why: use non-sRGB Bgra8Unorm/Rgba8Unorm so semi-transparent borders, glows, and AA text blend in sRGB space identically to CSS/Electron and offscreen PNG renders.
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .or_else(|| caps.formats.iter().copied().find(|f| !f.is_srgb()))
            .unwrap_or(caps.formats[0]);
        let alpha_mode = if matches!(self.state.view_mode, ViewMode::QuickEntry) {
            caps.alpha_modes
                .iter()
                .copied()
                .find(|m| *m == wgpu::CompositeAlphaMode::PreMultiplied)
                .or_else(|| {
                    caps.alpha_modes
                        .iter()
                        .copied()
                        .find(|m| *m == wgpu::CompositeAlphaMode::PostMultiplied)
                })
                .unwrap_or(caps.alpha_modes[0])
        } else {
            caps.alpha_modes
                .iter()
                .copied()
                .find(|m| *m == wgpu::CompositeAlphaMode::Opaque)
                .unwrap_or(caps.alpha_modes[0])
        };
        let phys = window.inner_size();
        let mut surface_config = surface
            .get_default_config(&gpu.adapter, phys.width.max(1), phys.height.max(1))
            .unwrap_or_else(|| {
                let mut cfg = surface
                    .get_default_config(&gpu.adapter, 1, 1)
                    .expect("surface compatible with adapter");
                cfg.width = phys.width.max(1);
                cfg.height = phys.height.max(1);
                cfg
            });
        surface_config.format = format;
        surface_config.present_mode = wgpu::PresentMode::Fifo;
        surface_config.alpha_mode = alpha_mode;
        surface_config.desired_maximum_frame_latency = 1;
        surface.configure(&gpu.device, &surface_config);
        let mut renderer = UiRenderer::new(&gpu.device, &gpu.queue);
        images::connect(
            renderer.images_mut(),
            self.live_client.as_ref(),
            &self.failed_images,
        );
        let proxy = self.proxy.clone();
        renderer.images_mut().set_waker(Arc::new(move || {
            let _ = proxy.send_event(AppUserEvent::ImageReady);
        }));
        self.layout_dirty = true;
        self.redraw_needed = true;
        window.request_redraw();
        self.window_state = Some(WindowRenderState {
            window,
            surface,
            surface_config,
            gpu,
            renderer,
            accessibility,
        });
        self.refresh_frame_interval();
        self.next_anim_frame = Instant::now() + self.frame_interval;
    }
}

impl ApplicationHandler<AppUserEvent> for RogerAppHandler {
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: AppUserEvent) {
        match event {
            AppUserEvent::Wake => {
                if self.drain_live_events() {
                    if let Some(ws) = &self.window_state {
                        ws.window.request_redraw();
                    }
                }
            }
            AppUserEvent::ImageReady => {
                self.report_failed_images();
                if let Some(ws) = &self.window_state {
                    ws.window.request_redraw();
                }
            }
            AppUserEvent::Accessibility(event) => {
                if let A11yWindowEvent::ActionRequested(request) = event.window_event {
                    let command = self
                        .window_state
                        .as_ref()
                        .and_then(|ws| ws.accessibility.command(request));
                    if let Some(command) = command {
                        for action in self.input.assist(command, &self.last_frame) {
                            self.dispatch_action(action);
                        }
                    }
                }
                self.mark_dirty();
            }
            AppUserEvent::Native(_) => {}
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.open_window(event_loop, |attributes| attributes);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let mut scale = 1.0;
        if let Some(ws) = &mut self.window_state {
            scale = ws.window.scale_factor() * f64::from(self.zoom);
            ws.accessibility.process_event(&ws.window, &event);
        }
        let input = self.input.translate(&event, scale);
        match event {
            WindowEvent::CloseRequested => self.native_requests.push(NativeRequest::Close),
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                self.input.refresh_preferences();
                if let Some(input) = input {
                    self.send_input(input);
                }
                if let Some(ws) = &self.window_state {
                    layout_macos_traffic_lights(&ws.window);
                }
            }
            WindowEvent::Occluded(occluded) => {
                self.window_occluded = occluded;
                if !occluded {
                    self.mark_dirty();
                }
            }
            WindowEvent::Moved(_) => {
                self.refresh_frame_interval();
            }
            WindowEvent::Resized(new_size) => {
                self.refresh_frame_interval();
                if let Some(ws) = &self.window_state {
                    layout_macos_traffic_lights(&ws.window);
                    if new_size.width > 0 && new_size.height > 0 {
                        self.layout_dirty = true;
                        self.redraw_needed = true;
                        ws.window.request_redraw();
                    }
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.refresh_frame_interval();
                self.mark_dirty();
            }
            WindowEvent::CursorMoved { .. } => {
                let at = self.input.pointer();
                if let Some(origin) = self.titlebar_drag_origin {
                    if (at.x - origin.x).hypot(at.y - origin.y) >= 2.0 {
                        self.titlebar_drag_origin = None;
                        self.last_titlebar_click = None;
                        if self.input.ui.pressed_test_id.is_some() {
                            self.mark_dirty();
                        }
                        self.input.ui.cancel_pointer();
                        if let Some(ws) = &self.window_state {
                            let _ = ws.window.drag_window();
                        }
                        return;
                    }
                }
                self.send_input(InputEvent::PointerMove(at));
                self.sync_cursor();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } if button_navigation(button).is_some() => {
                if let Some(action) = button_navigation(button) {
                    self.dispatch_action(action.into());
                }
                self.mark_dirty();
            }
            WindowEvent::MouseInput { .. } => {
                self.titlebar_drag_origin = None;
                let Some(input) = input else {
                    return;
                };
                let pressed = matches!(
                    input,
                    InputEvent::PointerDown {
                        button: PointerButton::Primary,
                        ..
                    }
                );
                let opens_menu = matches!(
                    input,
                    InputEvent::PointerDown {
                        button: PointerButton::Secondary,
                        ..
                    }
                );
                let handled = self.send_input(input);
                if opens_menu && !handled {
                    self.native_requests.push(NativeRequest::ContextMenu);
                    self.mark_dirty();
                }
                if !pressed {
                    return;
                }
                let at = self.input.pointer();
                let in_titlebar_zone = self.state.view_mode == ViewMode::Main
                    && (0.0..=44.0).contains(&at.y)
                    && at.x >= 76.0
                    && !self.state.settings_open
                    && !self.state.setup_open;
                if handled || !in_titlebar_zone {
                    self.last_titlebar_click = None;
                    self.mark_dirty();
                    return;
                }
                let now = Instant::now();
                let threshold = macos_double_click_interval();
                if is_titlebar_double_click(self.last_titlebar_click, now, at, threshold) {
                    self.last_titlebar_click = None;
                    if self.input.ui.pressed_test_id.is_some() {
                        self.mark_dirty();
                    }
                    self.input.ui.cancel_pointer();
                    if let Some(ws) = &self.window_state {
                        perform_macos_titlebar_double_click(&ws.window);
                    }
                } else {
                    self.last_titlebar_click = Some((now, at));
                    self.titlebar_drag_origin = Some(at);
                }
            }
            WindowEvent::KeyboardInput { event: ref press, .. } if press.state.is_pressed() => {
                if let Some(action) = self.shortcut_action(press) {
                    self.dispatch_action(action);
                    self.mark_dirty();
                    return;
                }
                let (key, mods) = match input {
                    Some(InputEvent::KeyDown { key, modifiers }) => {
                        if self.send_input(InputEvent::KeyDown { key, modifiers }) {
                            return;
                        }
                        (Some(key), modifiers)
                    }
                    _ => (None, Modifiers::default()),
                };
                if mods.cmd {
                    match key {
                        Some(KeyCode::Char('q')) | Some(KeyCode::Char('Q')) => {
                            event_loop.exit();
                            return;
                        }
                        Some(KeyCode::Char('h')) | Some(KeyCode::Char('H')) => {
                            hide_macos_application();
                            return;
                        }
                        Some(KeyCode::Char('m')) | Some(KeyCode::Char('M')) => {
                            if let Some(ws) = &self.window_state {
                                minimize_macos_window(&ws.window);
                            }
                            return;
                        }
                        Some(KeyCode::Char('f')) | Some(KeyCode::Char('F')) if mods.ctrl => {
                            if let Some(ws) = &self.window_state {
                                toggle_macos_fullscreen(&ws.window);
                            }
                            return;
                        }
                        Some(KeyCode::Char('w')) | Some(KeyCode::Char('W')) => {
                            if self.has_dismissible_overlay() {
                                self.input.ui.focus.focused_test_id = None;
                                self.dispatch_action(UiAction::CloseOverlay);
                            } else {
                                self.native_requests.push(NativeRequest::Close);
                                return;
                            }
                        }
                        Some(KeyCode::Char('v')) | Some(KeyCode::Char('V')) => {
                            self.paste_into_plain_field(false);
                        }
                        Some(KeyCode::Char('r')) | Some(KeyCode::Char('R')) => {
                            self.dispatch_action(UiAction::ReloadTokens);
                            self.dispatch_action(UiAction::ReloadViews);
                        }
                        Some(KeyCode::Char('t')) | Some(KeyCode::Char('T')) => {
                            self.dispatch_action(UiAction::CycleTheme);
                        }
                        Some(KeyCode::Char('o')) | Some(KeyCode::Char('O')) => {
                            let next = match self.state.canvas_mode {
                                CanvasMode::Cards => CanvasMode::Orbit25,
                                CanvasMode::Orbit25 => CanvasMode::Cards,
                            };
                            self.dispatch_action(UiAction::SetCanvasMode(next));
                        }
                        _ => {}
                    }
                } else {
                    match key {
                        Some(KeyCode::Enter) => self.dispatch_action(UiAction::SubmitActiveInput),
                        Some(KeyCode::Backspace) => {
                            self.dispatch_action(UiAction::BackspaceInput);
                        }
                        Some(KeyCode::Escape) => {
                            self.input.ui.focus.focused_test_id = None;
                            self.dispatch_action(UiAction::CloseOverlay);
                        }
                        _ => {
                            if let Some(InputEvent::TextInput(text)) = self.input.typed(&event) {
                                if !self.send_input(InputEvent::TextInput(text.clone())) {
                                    self.dispatch_action(UiAction::TypeText(text));
                                }
                            }
                        }
                    }
                }
                self.mark_dirty();
            }
            WindowEvent::RedrawRequested => {
                self.drain_live_events();
                self.check_hot_reload();
                self.render_now();
            }
            _ => {
                if let Some(input) = input {
                    self.send_input(input);
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.sync_with_system(event_loop);
        let dirty = self.drain_live_events() || self.check_hot_reload();
        let files = self
            .window_state
            .as_ref()
            .and_then(|ws| self.input.poll_files(&ws.window, self.zoom));
        if let Some(files) = files {
            self.send_files(files);
        }
        let now = Instant::now();
        let gliding = self.input.ui.is_animating();
        let pulsing = self.pulse_is_animating();
        if (self.is_animating() || gliding) && now >= self.next_anim_frame {
            self.redraw_needed = true;
            self.layout_dirty |= gliding;
            let next = self.next_anim_frame + self.frame_interval;
            self.next_anim_frame = if next <= now {
                now + self.frame_interval
            } else {
                next
            };
        }
        if self.stream_dirty && now >= self.next_stream_draw {
            self.stream_dirty = false;
            self.layout_dirty = true;
            self.redraw_needed = true;
            self.next_stream_draw = now + STREAM_COALESCE_INTERVAL;
        }
        if pulsing && now >= self.next_pulse_frame {
            self.redraw_needed = true;
            self.layout_dirty = true;
            self.next_pulse_frame = now + PULSE_INTERVAL;
        }
        let tooltip = self.input.ui.next_tooltip(&self.last_frame);
        let blink = self.input.ui.next_blink(&self.last_frame);
        let due = |at: Option<f64>| at.is_some_and(|at| at <= self.input.now());
        self.layout_dirty |= due(tooltip);
        self.redraw_needed |= due(tooltip) || due(blink);
        if dirty || self.redraw_needed {
            if let Some(ws) = &self.window_state {
                ws.window.request_redraw();
            }
        }

        let animation = (self.is_animating() || gliding).then_some(self.next_anim_frame);
        let pulse = pulsing.then_some(self.next_pulse_frame);
        let stream = self.stream_dirty.then_some(self.next_stream_draw);
        let hot_reload = self
            .views
            .is_dylib_loaded()
            .then(|| now + Duration::from_millis(750));
        let file_poll = self
            .input
            .files_over()
            .then(|| now + Duration::from_millis(50));
        let wake = [tooltip, blink]
            .into_iter()
            .flatten()
            .map(|at| self.input.instant(at))
            .chain(animation)
            .chain(pulse)
            .chain(stream)
            .chain(hot_reload)
            .chain(file_poll)
            .chain(self.next_tick_in().map(|wait| now + wait))
            // why: anything already due has asked for a redraw; waiting for a past time would spin.
            .filter(|at| *at > now)
            .min();
        event_loop.set_control_flow(wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

pub fn is_titlebar_double_click(
    last_click: Option<(Instant, Point)>,
    now: Instant,
    pos: Point,
    interval: Duration,
) -> bool {
    let Some((prev_time, prev_pos)) = last_click else {
        return false;
    };
    now.saturating_duration_since(prev_time) <= interval
        && (pos.x - prev_pos.x).hypot(pos.y - prev_pos.y) <= 5.0
}

fn button_navigation(button: MouseButton) -> Option<ShellAction> {
    match button {
        MouseButton::Back => Some(ShellAction::NavigateBack),
        MouseButton::Forward => Some(ShellAction::NavigateForward),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
fn release_malloc_pressure() {
    extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: passing null asks libmalloc to release unused pages across all default zones.
    unsafe {
        let _ = malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

#[cfg(not(target_os = "macos"))]
fn release_malloc_pressure() {}

pub fn run_gui(opts: GuiLaunchOptions, native: NativeOptions) -> Result<()> {
    native::run(opts, native)
}

fn inline_errors(tree: &UiTree) -> Vec<String> {
    tree.nodes
        .iter()
        .filter(|node| node.role == Role::Alert)
        .filter(|node| {
            let id = node.test_id.as_deref().unwrap_or_default();
            !id.starts_with("toast") && !id.ends_with(":discard")
        })
        .filter_map(|node| {
            let mut said = node.label.clone();
            let mut waiting = node.children.clone();
            while let Some(child) = waiting.pop().and_then(|id| tree.get(id)) {
                if !child.label.is_empty() && !said.contains(&child.label) {
                    said = format!("{said} {}", child.label);
                }
                waiting.extend(child.children.iter().rev());
            }
            Some(said.trim().to_string()).filter(|said| !said.is_empty())
        })
        .collect()
}

// why: nobody watches a hidden or unfocused window, so drawing it only spends power.
fn orbit_moves(shown: bool, reduced_motion: bool, watched: bool) -> bool {
    shown && !reduced_motion && watched
}

fn orbit_slows_for_hover(
    hovered: Option<&str>,
    hovered_dock_task: Option<&str>,
    tracks_thread: impl FnOnce(&str) -> bool,
) -> bool {
    if hovered.is_some_and(|id| id.starts_with("orbit-bot-") || id.starts_with("orbit-card-")) {
        return true;
    }
    hovered_dock_task.is_some_and(tracks_thread)
}

fn wall_beat_tick(now_ms: i64) -> u32 {
    if now_ms <= 0 {
        return 0;
    }
    ((now_ms / i64::from(ROBOT_TICK_MS)) as u32).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orbit_hover_slowdown_and_wall_clock_beat_tick() {
        assert!(orbit_slows_for_hover(Some("orbit-bot-0"), None, |_| false));
        assert!(orbit_slows_for_hover(Some("task-row-otask_1"), Some("otask_1"), |id| id == "otask_1"));
        assert!(!orbit_slows_for_hover(Some("task-row-done"), Some("done"), |id| id == "otask_1"));
        assert!(orbit_slows_for_hover(None, Some("otask_1"), |id| id == "otask_1"));
        assert!(orbit_slows_for_hover(Some("orbit-card-0"), None, |_| false));
        assert!(!orbit_slows_for_hover(Some("orbit-planet-0"), None, |_| true));
        assert!(!orbit_slows_for_hover(None, None, |_| true));

        assert_eq!(wall_beat_tick(0), 0);
        assert_eq!(wall_beat_tick(180), 1);
        assert_eq!(wall_beat_tick(360), 2);
        assert_eq!(wall_beat_tick(1_760_000_000_000) + 1, wall_beat_tick(1_760_000_000_180));
    }

    #[test]
    fn the_orbit_only_moves_when_someone_can_see_it_and_wants_motion() {
        assert!(orbit_moves(true, false, true));
        assert!(!orbit_moves(false, false, true));
        assert!(!orbit_moves(true, true, true));
        assert!(!orbit_moves(true, false, false));
    }

    #[test]
    fn frame_interval_adapts_to_any_display_hz_and_override() {
        let d60 = frame_interval_for_refresh(None, Some(60_000));
        assert!((d60.as_secs_f64() - 1.0 / 60.0).abs() < 1e-5);

        let d120 = frame_interval_for_refresh(None, Some(120_000));
        assert!((d120.as_secs_f64() - 1.0 / 120.0).abs() < 1e-5);

        let d144 = frame_interval_for_refresh(None, Some(144_000));
        assert!((d144.as_secs_f64() - 1.0 / 144.0).abs() < 1e-5);

        let d240 = frame_interval_for_refresh(None, Some(240_000));
        assert!((d240.as_secs_f64() - 1.0 / 240.0).abs() < 1e-5);

        let d_override = frame_interval_for_refresh(Some(165.0), Some(60_000));
        assert!((d_override.as_secs_f64() - 1.0 / 165.0).abs() < 1e-5);

        let d_fallback = frame_interval_for_refresh(None, None);
        assert!((d_fallback.as_secs_f64() - 1.0 / 60.0).abs() < 1e-5);
    }

    #[test]
    fn side_buttons_and_swipes_go_back_and_forward() {
        let (back, forward) = (ShellAction::NavigateBack, ShellAction::NavigateForward);
        assert_eq!(button_navigation(MouseButton::Back), Some(back.clone()));
        assert_eq!(button_navigation(MouseButton::Forward), Some(forward.clone()));
        assert_eq!(button_navigation(MouseButton::Left), None);
        assert_eq!(roger_shell::swipe_navigation(1.0), Some(back));
        assert_eq!(roger_shell::swipe_navigation(-1.0), Some(forward));
        assert_eq!(roger_shell::swipe_navigation(0.0), None);
    }

    #[test]
    fn titlebar_double_click_respects_interval_and_distance() {
        let t0 = Instant::now();
        let interval = Duration::from_millis(500);
        let p0 = Point::new(220.0, 20.0);

        assert!(!is_titlebar_double_click(None, t0, p0, interval));
        assert!(is_titlebar_double_click(
            Some((t0, p0)),
            t0 + Duration::from_millis(220),
            Point::new(222.0, 21.0),
            interval,
        ));
        assert!(!is_titlebar_double_click(
            Some((t0, p0)),
            t0 + Duration::from_millis(650),
            p0,
            interval,
        ));
        assert!(!is_titlebar_double_click(
            Some((t0, p0)),
            t0 + Duration::from_millis(120),
            Point::new(235.0, 20.0),
            interval,
        ));
    }
}
