mod native;

pub use native::{HeadlessOptions, NativeOptions};

use crate::backend::BackendHandle;
use crate::hot_loader::HotViewEngine;
use crate::input::Input;
use anyhow::Result;
use native::{NativeAppEvent, NativeRequest, SessionId};
use roger_core::{
    compute_orbit_scene, CanvasMode, Color, CursorKind, FrameOutput, InputEvent, KeyCode, Modifiers,
    PaintCommand, Point, PointerButton, Rect, Size, ThemeMode, UiAction, UiCommand, ViewMode,
};
use roger_gpu::{wgpu, GpuDevice, OffscreenRenderer, UiRenderer};
use roger_kit::interaction::cursor_at;
use roger_protocol::{
    AppSettings, GitDiffResponse, LinearAssignedIssue, OrchDecision, OrchDecisionChatMessage,
    OrchEvent, OrchStandaloneChat, OrchTask, OrchTaskStatus, ServerEvent, SlackThread,
    StateSnapshotBundle, TaskDetailResponse,
};
use roger_shell::web::WebHost;
use roger_shell::{
    configure_macos_window, hide_macos_application, layout_macos_traffic_lights,
    macos_double_click_interval, map_cursor, minimize_macos_window,
    perform_macos_titlebar_double_click, sync_macos_window_appearance, toggle_macos_fullscreen,
    window_attributes, A11yEvent, A11yWindowEvent, AccessKitBridge, WindowConfig, WindowRole,
};
use roger_state::{AppState, BackendClient, BackendEffect, ConnectionStatus, WakeCallback};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::{Window, WindowAttributes, WindowId};

const HOT_CHECK_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug)]
enum AppUserEvent {
    Wake,
    Native(NativeAppEvent),
    Accessibility(A11yEvent),
}

impl From<A11yEvent> for AppUserEvent {
    fn from(event: A11yEvent) -> Self {
        Self::Accessibility(event)
    }
}

enum BackendAsyncResult {
    TaskDiff {
        task_id: String,
        diff: GitDiffResponse,
    },
    TaskDetail(TaskDetailResponse),
    DecisionChat {
        decision_id: String,
        messages: Vec<OrchDecisionChatMessage>,
    },
    LinearIssues(Vec<LinearAssignedIssue>),
    SlackThreads(Vec<SlackThread>),
    TaskUpdated(OrchTask),
    TaskCreated(OrchTask),
    TaskMessageSent {
        task_id: String,
        task: OrchTask,
        content: String,
        was_waiting: bool,
    },
    StandaloneChatUpdated(OrchStandaloneChat),
    DecisionResolved(OrchDecision),
    SettingsUpdated(AppSettings),
    Toast(String),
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

struct WindowRenderState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    gpu: GpuDevice,
    renderer: UiRenderer,
    accessibility: AccessKitBridge,
}

/// Stands in for the window of a headless app.
struct Offscreen {
    viewport: Size,
    scale: f32,
    renderer: OffscreenRenderer,
}

struct RogerAppHandler {
    id: SessionId,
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
    last_anim_tick: Instant,
    next_anim_frame: Instant,
    frame_interval: Duration,
    fps_override: Option<f32>,
    last_orbit_planet_pos: Vec<(i32, i32)>,
    last_hot_check: Instant,
    window_state: Option<WindowRenderState>,
    offscreen: Option<Offscreen>,
    runtime: Option<tokio::runtime::Runtime>,
    live_client: Option<BackendClient>,
    backend: Option<Rc<BackendHandle>>,
    ws_event_rx: Option<mpsc::UnboundedReceiver<ServerEvent>>,
    ws_status_rx: Option<mpsc::UnboundedReceiver<ConnectionStatus>>,
    resync_tx: Option<mpsc::UnboundedSender<StateSnapshotBundle>>,
    resync_rx: Option<mpsc::UnboundedReceiver<StateSnapshotBundle>>,
    backend_result_tx: mpsc::UnboundedSender<BackendAsyncResult>,
    backend_result_rx: mpsc::UnboundedReceiver<BackendAsyncResult>,
    wake: WakeCallback,
}

impl RogerAppHandler {
    fn new(id: SessionId, opts: GuiLaunchOptions, proxy: EventLoopProxy<AppUserEvent>) -> Self {
        let wake: WakeCallback = {
            let proxy = proxy.clone();
            Arc::new(move || {
                let _ = proxy.send_event(AppUserEvent::Wake);
            })
        };
        let (backend_result_tx, backend_result_rx) = mpsc::unbounded_channel();

        let mut runtime = None;
        let mut ws_event_rx = None;
        let mut ws_status_rx = None;
        let mut resync_tx = None;
        let mut resync_rx = None;
        let mut state = opts.state;
        state.read_only = opts.read_only;
        let live_client = opts
            .live_client
            .map(|client| client.with_read_only(opts.read_only));

        if let Some(client) = &live_client {
            if let Ok(rt) = tokio::runtime::Runtime::new() {
                let (ev_tx, ev_rx) = mpsc::unbounded_channel();
                let (st_tx, st_rx) = mpsc::unbounded_channel();
                let (rs_tx, rs_rx) = mpsc::unbounded_channel();

                {
                    let _enter = rt.enter();
                    let _handle = client.spawn_ws_stream_with_resync(
                        ev_tx,
                        st_tx.clone(),
                        Some(rs_tx.clone()),
                        Some(Arc::clone(&wake)),
                    );
                }

                let boot_client = client.clone();
                let boot_resync_tx = rs_tx.clone();
                let boot_status_tx = st_tx;
                let boot_result_tx = backend_result_tx.clone();
                let boot_wake = Arc::clone(&wake);
                rt.spawn(async move {
                    match boot_client.fetch_bootstrap().await {
                        Ok(bundle) => {
                            let _ = boot_resync_tx.send(bundle);
                        }
                        Err(err) => {
                            let msg = err.to_string();
                            let _ = boot_status_tx.send(ConnectionStatus::Offline(msg.clone()));
                            let _ = boot_result_tx.send(BackendAsyncResult::Toast(format!(
                                "Backend error: {msg}"
                            )));
                        }
                    }
                    boot_wake();
                });

                ws_event_rx = Some(ev_rx);
                ws_status_rx = Some(st_rx);
                resync_tx = Some(rs_tx);
                resync_rx = Some(rs_rx);
                runtime = Some(rt);
            }
        }

        if let Some(backend) = &opts.backend {
            backend.wake_with(Arc::clone(&wake));
        }

        let last_dark_mode = matches!(state.theme, ThemeMode::Dark);
        Self {
            id,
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
            last_anim_tick: Instant::now(),
            next_anim_frame: Instant::now(),
            frame_interval: frame_interval_for_refresh(opts.fps_override, None),
            fps_override: opts.fps_override,
            last_orbit_planet_pos: Vec::new(),
            last_hot_check: Instant::now(),
            window_state: None,
            offscreen: None,
            runtime,
            live_client,
            backend: opts.backend,
            ws_event_rx,
            ws_status_rx,
            resync_tx,
            resync_rx,
            backend_result_tx,
            backend_result_rx,
            wake,
        }
    }

    fn is_animating(&self) -> bool {
        self.state.view_mode == ViewMode::Main && self.state.canvas_mode == CanvasMode::Orbit25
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

    fn drain_live_events(&mut self) -> bool {
        let mut dirty = false;
        if let Some(rx) = &mut self.ws_event_rx {
            while let Ok(ev) = rx.try_recv() {
                if let Some(notification) = self.state.notification_for(&ev) {
                    self.native_requests.push(NativeRequest::Notify(notification));
                }
                self.state.apply_server_event(ev);
                dirty = true;
            }
        }
        if let Some(rx) = &mut self.ws_status_rx {
            while let Ok(st) = rx.try_recv() {
                self.state.connection = st;
                self.state.bump_rev();
                dirty = true;
            }
        }
        if let Some(rx) = &mut self.resync_rx {
            while let Ok(bundle) = rx.try_recv() {
                self.state.apply_bootstrap(bundle);
                if matches!(
                    self.state.connection,
                    ConnectionStatus::Connecting | ConnectionStatus::Offline(_)
                ) {
                    self.state.connection = ConnectionStatus::Connected;
                }
                dirty = true;
            }
        }
        while let Ok(result) = self.backend_result_rx.try_recv() {
            match result {
                BackendAsyncResult::TaskDiff { task_id, diff } => {
                    self.state.apply_task_diff(task_id, diff);
                }
                BackendAsyncResult::TaskDetail(detail) => {
                    self.state.apply_task_detail(detail);
                }
                BackendAsyncResult::DecisionChat {
                    decision_id,
                    messages,
                } => {
                    self.state.apply_decision_chat(decision_id, messages);
                }
                BackendAsyncResult::LinearIssues(issues) => {
                    self.state.apply_linear_issues(issues);
                }
                BackendAsyncResult::SlackThreads(threads) => {
                    self.state.apply_slack_threads(threads);
                }
                BackendAsyncResult::TaskUpdated(task) => {
                    self.state
                        .apply_orch_event(OrchEvent::TaskUpdated { task });
                }
                BackendAsyncResult::TaskCreated(task) => {
                    let title = task.title.clone();
                    self.state
                        .apply_orch_event(OrchEvent::TaskCreated { task });
                    self.state.status_toast = Some(format!("Started “{title}”"));
                    self.state.bump_rev();
                }
                BackendAsyncResult::TaskMessageSent {
                    task_id,
                    task,
                    content,
                    was_waiting,
                } => {
                    let is_running = task.status == OrchTaskStatus::Running;
                    self.state
                        .apply_orch_event(OrchEvent::TaskUpdated { task });
                    if was_waiting && is_running {
                        self.state
                            .resolve_pending_decisions_for_new_turn(&task_id, Some(&content));
                    }
                }
                BackendAsyncResult::StandaloneChatUpdated(chat) => {
                    self.state
                        .apply_orch_event(OrchEvent::StandaloneChatUpdated {
                            side_chat: Box::new(chat),
                        });
                }
                BackendAsyncResult::DecisionResolved(decision) => {
                    self.state.apply_orch_event(OrchEvent::DecisionResolved {
                        decision,
                        task_title: String::new(),
                    });
                }
                BackendAsyncResult::SettingsUpdated(settings) => {
                    self.state.apply_app_settings(settings);
                }
                BackendAsyncResult::Toast(message) => {
                    if message.starts_with("Backend error:") {
                        self.state.set_error_toast(message);
                    } else {
                        self.state.set_info_toast(message);
                    }
                    self.state.bump_rev();
                }
            }
            dirty = true;
        }
        if dirty {
            self.sync_window_theme();
            self.layout_dirty = true;
            self.redraw_needed = true;
        }
        dirty
    }

    fn check_hot_reload_now(&mut self) {
        self.last_hot_check -= HOT_CHECK_INTERVAL;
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
        if let Some(effect) = self.state.apply_action(action) {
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
                BackendEffect::AttachFiles(paths) => self.attach_files(&paths),
                BackendEffect::Native(action) => {
                    self.native_requests.push(NativeRequest::Action(action));
                }
                BackendEffect::ResolveDecision { decision_id, body } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.resolve_decision(&decision_id, &body).await {
                                Ok(decision) => {
                                    let _ = tx.send(BackendAsyncResult::DecisionResolved(decision));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::SendLauncherMessage { chat_id, content } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        if let Some(cid) = chat_id {
                            let c = client.clone();
                            let tx = self.backend_result_tx.clone();
                            let wake = Arc::clone(&self.wake);
                            rt.spawn(async move {
                                if let Err(e) = c.send_chat_message(&cid, &content).await {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                    wake();
                                }
                            });
                        } else {
                            self.state.status_toast =
                                Some("Backend error: no active orchestrator chat".to_string());
                            self.state.bump_rev();
                        }
                    }
                }
                BackendEffect::MergeTask { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            if let Err(e) = c.merge_task(&task_id).await {
                                let _ = tx.send(BackendAsyncResult::Toast(format!(
                                    "Backend error: {e}"
                                )));
                                wake();
                            }
                        });
                    }
                }
                BackendEffect::AcceptTask { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            if let Err(e) = c.accept_task(&task_id).await {
                                let _ = tx.send(BackendAsyncResult::Toast(format!(
                                    "Backend error: {e}"
                                )));
                                wake();
                            }
                        });
                    }
                }
                BackendEffect::CancelTask { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.cancel_task(&task_id).await {
                                Ok(task) => {
                                    let _ = tx.send(BackendAsyncResult::TaskUpdated(task));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::StopTask { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.stop_task(&task_id).await {
                                Ok(task) => {
                                    let _ = tx.send(BackendAsyncResult::TaskUpdated(task));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::UnblockTask { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.unblock_task(&task_id).await {
                                Ok(task) => {
                                    let _ = tx.send(BackendAsyncResult::TaskUpdated(task));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::SendTaskMessage { task_id, content } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let was_waiting = self.state.task_by_id(&task_id).is_some_and(|t| {
                            matches!(
                                t.status,
                                OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
                            )
                        });
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.send_task_message(&task_id, &content).await {
                                Ok(task) => {
                                    let _ = tx.send(BackendAsyncResult::TaskMessageSent {
                                        task_id,
                                        task,
                                        content,
                                        was_waiting,
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::SetTaskAutonomy {
                    task_id,
                    autonomy_mode,
                } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            if let Err(e) = c.set_task_autonomy(&task_id, autonomy_mode).await {
                                let _ = tx.send(BackendAsyncResult::Toast(format!(
                                    "Backend error: {e}"
                                )));
                                wake();
                            }
                        });
                    }
                }
                BackendEffect::RespondPermission {
                    permission_id,
                    body,
                } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            if let Err(e) = c.respond_permission(&permission_id, &body).await {
                                let _ = tx.send(BackendAsyncResult::Toast(format!(
                                    "Backend error: {e}"
                                )));
                                wake();
                            }
                        });
                    }
                }
                BackendEffect::RespondApproval { approval_id, body } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            if let Err(e) = c.respond_approval(&approval_id, &body).await {
                                let _ = tx.send(BackendAsyncResult::Toast(format!(
                                    "Backend error: {e}"
                                )));
                                wake();
                            }
                        });
                    }
                }
                BackendEffect::SendDecisionChat {
                    decision_id,
                    content,
                } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.send_decision_chat(&decision_id, &content).await {
                                Ok(()) => {
                                    if let Ok(messages) = c.fetch_decision_chat(&decision_id).await
                                    {
                                        let _ = tx.send(BackendAsyncResult::DecisionChat {
                                            decision_id,
                                            messages,
                                        });
                                        wake();
                                    }
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                    wake();
                                }
                            }
                        });
                    }
                }
                BackendEffect::PatchSettings { patch } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.patch_settings(&patch).await {
                                Ok(settings) => {
                                    let _ = tx.send(BackendAsyncResult::SettingsUpdated(settings));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::PatchStandaloneChat { chat_id, body } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.patch_standalone_chat(&chat_id, &body).await {
                                Ok(chat) => {
                                    let _ =
                                        tx.send(BackendAsyncResult::StandaloneChatUpdated(chat));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::DiscardStandaloneChat { chat_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.discard_standalone_chat(&chat_id).await {
                                Ok(chat) => {
                                    let _ =
                                        tx.send(BackendAsyncResult::StandaloneChatUpdated(chat));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::SpawnFollowupTasks {
                    source_task_id,
                    bodies,
                } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            for body in bodies {
                                match c.spawn_followup_task(&source_task_id, &body).await {
                                    Ok(task) => {
                                        let _ = tx.send(BackendAsyncResult::TaskCreated(task));
                                    }
                                    Err(e) => {
                                        let _ = tx.send(BackendAsyncResult::Toast(format!(
                                            "Failed to start thread: {e}"
                                        )));
                                    }
                                }
                                wake();
                            }
                        });
                    }
                }
                BackendEffect::FetchTaskDetail { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.fetch_task_detail(&task_id).await {
                                Ok(detail) => {
                                    let _ = tx.send(BackendAsyncResult::TaskDetail(detail));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::FetchTaskDiff { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.fetch_task_diff(&task_id).await {
                                Ok(diff) => {
                                    let _ = tx.send(BackendAsyncResult::TaskDiff { task_id, diff });
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::FetchDecisionChat { decision_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.fetch_decision_chat(&decision_id).await {
                                Ok(messages) => {
                                    let _ = tx.send(BackendAsyncResult::DecisionChat {
                                        decision_id,
                                        messages,
                                    });
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::RefreshBootstrap => {
                    if let (Some(rt), Some(client), Some(rtx)) =
                        (&self.runtime, &self.live_client, &self.resync_tx)
                    {
                        let c = client.clone();
                        let rtx = rtx.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.fetch_bootstrap().await {
                                Ok(bundle) => {
                                    let _ = rtx.send(bundle);
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::RefreshLinearIssues => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.fetch_linear_issues().await {
                                Ok(issues) => {
                                    let _ = tx.send(BackendAsyncResult::LinearIssues(issues));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
                BackendEffect::RefreshSlackThreads => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        let tx = self.backend_result_tx.clone();
                        let wake = Arc::clone(&self.wake);
                        rt.spawn(async move {
                            match c.fetch_slack_threads().await {
                                Ok(threads) => {
                                    let _ = tx.send(BackendAsyncResult::SlackThreads(threads));
                                }
                                Err(e) => {
                                    let _ = tx.send(BackendAsyncResult::Toast(format!(
                                        "Backend error: {e}"
                                    )));
                                }
                            }
                            wake();
                        });
                    }
                }
            }
        }
        self.sync_window_theme();
        self.layout_dirty = true;
        self.redraw_needed = true;
    }

    fn has_dismissible_overlay(&self) -> bool {
        self.state.settings_open
            || self.state.setup_open
            || self.state.inspector_task_id.is_some()
            || self.state.linear_pane_open
            || self.state.linear_filter_menu_open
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
                active_workers,
                scene,
                ..
            } = cmd
            {
                *cmd_time = time_sec;
                orbit_info = Some((*bounds, *active_workers, scene.clone()));
                break;
            }
        }
        let Some((bounds, active_workers, scene_params)) = orbit_info else {
            return true;
        };

        let orbit = compute_orbit_scene(bounds, time_sec, &scene_params, active_workers);
        let stage_w = bounds.width;
        let stage_h = bounds.height;
        let visible_planets = if scene_params.planet_count == 0 {
            5
        } else {
            scene_params.planet_count.min(5)
        };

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

        let hovering_bot = self
            .input
            .ui
            .focus
            .hovered_test_id
            .as_deref()
            .is_some_and(|id| id.starts_with("orbit-bot-"));
        if moved_label || hovering_bot {
            return true;
        }

        for region in &mut self.last_frame.hit_regions {
            let Some(tid) = region.test_id.as_deref() else {
                continue;
            };
            if let Some(rest) = tid.strip_prefix("orbit-planet-") {
                if let Ok(idx) = rest.parse::<usize>() {
                    if let Some(p) = orbit.planets.get(idx) {
                        let hit_size = (p.radius_px * 2.0 + 10.0).max(36.0);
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

    /// Lays out the current state; false when the views failed.
    fn layout_now(&mut self, time_sec: f32) -> bool {
        // why: focus moving during layout can change the state, which then needs one more pass.
        for _ in 0..3 {
            let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
            self.input.ui.advance(self.input.now());
            let (views, state, fonts, viewport) =
                (&self.views, &self.state, &self.fonts, self.last_viewport);
            let settled = self.input.ui.settle(&tokens, |ui| {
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
            let quick_entry = self.state.view_mode == ViewMode::QuickEntry;
            if quick_entry && self.input.ui.focus.focused_test_id.is_none() {
                let id = "launcher-input".to_string();
                self.input
                    .ui
                    .command(UiCommand::Focus { id }, &self.last_frame);
                self.layout_dirty = true;
            }
            for action in self.input.ui.take_actions() {
                self.dispatch_action(action);
            }
            if !self.layout_dirty {
                break;
            }
        }
        if self.is_animating() {
            let _ = self.advance_orbit_in_place(time_sec);
        }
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
        true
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

    /// Gives an event to the toolkit; false when the application may use it instead.
    fn send_input(&mut self, event: InputEvent) -> bool {
        let moving = matches!(event, InputEvent::PointerMove(_) | InputEvent::Scroll { .. });
        if self.layout_dirty && !moving && self.last_viewport.width > 0.0 {
            // why: a click or key must act on what the previous one led to, even when both
            // arrive before the next repaint.
            self.layout_now(self.view_time());
        }
        let was_hovered = self.input.ui.focus.hovered_test_id.clone();
        let response = self.input.handle(&event, &self.last_frame, &self.fonts);
        self.report_clipboard_problem();
        for action in response.actions {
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
        if response.handled || hover_shows {
            self.mark_dirty();
        }
        self.sync_page_focus();
        response.handled
    }

    fn view_time(&self) -> f32 {
        if self.is_animating() {
            self.orbit_time_sec
        } else {
            self.started_at.elapsed().as_secs_f32()
        }
    }

    fn render_now(&mut self) {
        let animating = self.is_animating();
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
        if animating {
            let hovering_bot = self
                .input
                .ui
                .focus
                .hovered_test_id
                .as_deref()
                .is_some_and(|id| id.starts_with("orbit-bot-"));
            let flow = if hovering_bot { 0.15 } else { 1.0 };
            self.orbit_time_sec += dt * flow;
        }
        let time_sec = self.view_time();

        if animating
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
        let renderer = UiRenderer::new(&gpu.device, &gpu.queue);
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
            WindowEvent::Focused(_) => {
                self.input.refresh_preferences();
                if let Some(input) = input {
                    self.send_input(input);
                }
                if let Some(ws) = &self.window_state {
                    layout_macos_traffic_lights(&ws.window);
                }
            }
            WindowEvent::Occluded(false) => self.mark_dirty(),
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
                        Some(KeyCode::Char(',')) => {
                            self.dispatch_action(UiAction::OpenSettings(
                                roger_core::SettingsSection::General,
                            ));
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
                        Some(KeyCode::Left) => {
                            self.dispatch_action(UiAction::PrevDeckCard);
                        }
                        Some(KeyCode::Right) => {
                            self.dispatch_action(UiAction::NextDeckCard);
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
            .chain(hot_reload)
            .chain(file_poll)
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

pub fn run_gui(opts: GuiLaunchOptions, native: NativeOptions) -> Result<()> {
    native::run(opts, native)
}

#[cfg(test)]
mod tests {
    use super::*;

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
