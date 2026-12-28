mod effects;
mod events;
mod frame;
mod hub;
mod images;
mod input_dispatch;
mod layout_stats;
mod native;
mod prefs;
mod window;

pub use native::{HeadlessOptions, NativeOptions};

use crate::backend::BackendHandle;
use crate::hot_loader::HotViewEngine;
use crate::input::Input;
use anyhow::Result;
use effects::{BackendLink, EventReplay};
use frame::frame_interval_for_refresh;
use layout_stats::{LayoutCause, LayoutDue, LayoutStats};
use native::{NativeAppEvent, NativeRequest, SessionId};
use roger_core::{CursorKind, FrameOutput, Point, Size, ThemeMode};
use roger_gpu::{wgpu, FrameCapture, GpuDevice, OffscreenRenderer, UiRenderer};
use roger_shell::web::WebHost;
use roger_shell::{sync_macos_window_appearance, A11yEvent, AccessKitBridge};
use roger_state::clock::now_ms;
use roger_state::{AppState, BackendClient, WakeCallback};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::Window;

const PULSE_INTERVAL: Duration = Duration::from_millis(80);
// why: ages and timers beside live work are only worked out by a layout.
const LIVE_LAYOUT_INTERVAL: Duration = Duration::from_secs(1);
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
    layout_due: LayoutDue,
    layout_stats: LayoutStats,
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
    last_layout_at: Instant,
    stream_dirty: bool,
    next_stream_draw: Instant,
    window_focused: bool,
    window_occluded: bool,
    frame_interval: Duration,
    fps_override: Option<f32>,
    last_orbit_pos: Vec<(i32, i32)>,
    last_hot_check: Instant,
    last_layout_ms: f64,
    first_picture_ms: Option<f64>,
    window_state: Option<WindowRenderState>,
    offscreen: Option<Offscreen>,
    frame_capture: FrameCapture,
    last_system_check: Option<Instant>,
    live_client: Option<BackendClient>,
    link: Option<BackendLink>,
    replay: Option<EventReplay>,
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
        let mut views = opts.views;
        views.set_wake(Arc::clone(&wake));

        let last_dark_mode = matches!(state.theme, ThemeMode::Dark);
        let mut first_layout = LayoutDue::default();
        first_layout.mark(LayoutCause::Window);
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
            views,
            input: Input::new(),
            last_frame: FrameOutput::default(),
            last_viewport: Size::new(0.0, 0.0),
            last_cursor: CursorKind::Default,
            layout_due: first_layout,
            layout_stats: LayoutStats::default(),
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
            last_layout_at: Instant::now(),
            stream_dirty: false,
            next_stream_draw: Instant::now(),
            window_focused: true,
            window_occluded: false,
            frame_interval: frame_interval_for_refresh(opts.fps_override, None),
            fps_override: opts.fps_override,
            last_orbit_pos: Vec::new(),
            last_hot_check: Instant::now(),
            last_layout_ms: 0.0,
            first_picture_ms: None,
            window_state: None,
            offscreen: None,
            frame_capture: FrameCapture::new(),
            last_system_check: None,
            live_client,
            link,
            replay: None,
            backend: opts.backend,
            failed_images: images::Failures::default(),
        }
    }

    fn mark_dirty(&mut self, cause: LayoutCause) {
        self.layout_due.mark(cause);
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

    fn check_hot_reload_now(&mut self) {
        self.last_hot_check = self
            .last_hot_check
            .checked_sub(HOT_CHECK_INTERVAL)
            .unwrap_or(self.last_hot_check);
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
            self.mark_dirty(LayoutCause::Native);
        }
    }
}

pub fn run_gui(opts: GuiLaunchOptions, native: NativeOptions) -> Result<()> {
    native::run(opts, native)
}
