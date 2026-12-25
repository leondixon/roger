use crate::hot_loader::HotViewEngine;
use anyhow::Result;
use roger_core::{
    compute_orbit_scene, CanvasMode, Color, CursorKind, FocusState, FrameOutput, KeyCode,
    PaintCommand, Point, Rect, Size, UiAction, ViewMode,
};
use roger_gpu::{wgpu, GpuDevice, UiRenderer};
use roger_protocol::ServerEvent;
use roger_shell::{
    configure_macos_window, layout_macos_traffic_lights, map_cursor, map_winit_key,
    window_attributes, WindowConfig, WindowRole,
};
use roger_state::{AppState, BackendClient, BackendEffect, ConnectionStatus};
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId};

pub struct GuiLaunchOptions {
    pub state: AppState,
    pub tokens: TokenStore,
    pub views: HotViewEngine,
    pub live_client: Option<BackendClient>,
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
}

struct RogerAppHandler {
    state: AppState,
    tokens: TokenStore,
    fonts: FontEngine,
    views: HotViewEngine,
    focus: FocusState,
    last_frame: FrameOutput,
    last_viewport: Size,
    last_cursor: CursorKind,
    layout_dirty: bool,
    redraw_needed: bool,
    pointer_pos: Point,
    modifiers: ModifiersState,
    started_at: Instant,
    orbit_time_sec: f32,
    last_anim_tick: Instant,
    next_anim_frame: Instant,
    frame_interval: Duration,
    fps_override: Option<f32>,
    last_orbit_planet_pos: Vec<(i32, i32)>,
    last_hot_check: Instant,
    window_state: Option<WindowRenderState>,
    runtime: Option<tokio::runtime::Runtime>,
    live_client: Option<BackendClient>,
    ws_event_rx: Option<mpsc::UnboundedReceiver<ServerEvent>>,
    ws_status_rx: Option<mpsc::UnboundedReceiver<ConnectionStatus>>,
}

impl RogerAppHandler {
    fn new(opts: GuiLaunchOptions) -> Self {
        let mut runtime = None;
        let mut ws_event_rx = None;
        let mut ws_status_rx = None;
        let mut state = opts.state;

        if let Some(client) = &opts.live_client {
            if let Ok(rt) = tokio::runtime::Runtime::new() {
                if let Ok(snapshot) = rt.block_on(client.fetch_orchestrator()) {
                    state.apply_snapshot(snapshot);
                    state.connection = ConnectionStatus::Connected;
                }
                let (ev_tx, ev_rx) = mpsc::unbounded_channel();
                let (st_tx, st_rx) = mpsc::unbounded_channel();
                let ws_client = client.clone();
                rt.spawn(async move {
                    let _handle = ws_client.spawn_ws_stream(ev_tx, st_tx);
                    std::future::pending::<()>().await;
                });
                ws_event_rx = Some(ev_rx);
                ws_status_rx = Some(st_rx);
                runtime = Some(rt);
            }
        }

        Self {
            state,
            tokens: opts.tokens,
            fonts: FontEngine::new(),
            views: opts.views,
            focus: FocusState::default(),
            last_frame: FrameOutput::default(),
            last_viewport: Size::new(0.0, 0.0),
            last_cursor: CursorKind::Default,
            layout_dirty: true,
            redraw_needed: true,
            pointer_pos: Point::new(-1.0, -1.0),
            modifiers: ModifiersState::empty(),
            started_at: Instant::now(),
            orbit_time_sec: 0.0,
            last_anim_tick: Instant::now(),
            next_anim_frame: Instant::now(),
            frame_interval: frame_interval_for_refresh(opts.fps_override, None),
            fps_override: opts.fps_override,
            last_orbit_planet_pos: Vec::new(),
            last_hot_check: Instant::now(),
            window_state: None,
            runtime,
            live_client: opts.live_client,
            ws_event_rx,
            ws_status_rx,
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

    fn drain_live_events(&mut self) -> bool {
        let mut dirty = false;
        if let Some(rx) = &mut self.ws_event_rx {
            while let Ok(ev) = rx.try_recv() {
                self.state.apply_server_event(ev);
                dirty = true;
            }
        }
        if let Some(rx) = &mut self.ws_status_rx {
            while let Ok(st) = rx.try_recv() {
                self.state.connection = st;
                dirty = true;
            }
        }
        if dirty {
            self.layout_dirty = true;
            self.redraw_needed = true;
        }
        dirty
    }

    fn check_hot_reload(&mut self) -> bool {
        if self.last_hot_check.elapsed() < Duration::from_millis(500) {
            return false;
        }
        self.last_hot_check = Instant::now();
        let mut changed = false;
        if matches!(self.tokens.reload_if_changed(), Ok(true)) {
            self.state.status_toast = Some(format!(
                "Hot-reloaded tokens (v{})",
                self.tokens.generation()
            ));
            changed = true;
        }
        if matches!(self.views.reload_if_changed(), Ok(true)) {
            self.state.status_toast = Some(format!(
                "Hot-reloaded roger-views dylib (v{})",
                self.views.generation()
            ));
            changed = true;
        }
        if changed {
            self.layout_dirty = true;
            self.redraw_needed = true;
        }
        changed
    }

    fn dispatch_action(&mut self, action: UiAction) {
        if let Some(effect) = self.state.apply_action(action) {
            match effect {
                BackendEffect::ReloadTokens => {
                    let _ = self.tokens.force_reload();
                    self.state.status_toast = Some(format!(
                        "Tokens reloaded (v{})",
                        self.tokens.generation()
                    ));
                }
                BackendEffect::ReloadViews => {
                    let _ = self.views.force_reload();
                    self.state.status_toast = Some(format!(
                        "Views reloaded (v{})",
                        self.views.generation()
                    ));
                }
                BackendEffect::ToggleQuickEntry => {
                    self.state.view_mode = match self.state.view_mode {
                        ViewMode::Main => ViewMode::QuickEntry,
                        ViewMode::QuickEntry => ViewMode::Main,
                    };
                }
                BackendEffect::ResolveDecision { decision_id, body } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        rt.spawn(async move {
                            let _ = c.resolve_decision(&decision_id, &body).await;
                        });
                    }
                }
                BackendEffect::SendLauncherMessage { chat_id, content } => {
                    if let (Some(rt), Some(client), Some(cid)) =
                        (&self.runtime, &self.live_client, chat_id)
                    {
                        let c = client.clone();
                        rt.spawn(async move {
                            let _ = c.send_chat_message(&cid, &content).await;
                        });
                    }
                }
                BackendEffect::MergeTask { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        rt.spawn(async move {
                            let _ = c.merge_task(&task_id).await;
                        });
                    }
                }
                BackendEffect::AcceptTask { task_id } => {
                    if let (Some(rt), Some(client)) = (&self.runtime, &self.live_client) {
                        let c = client.clone();
                        rt.spawn(async move {
                            let _ = c.accept_task(&task_id).await;
                        });
                    }
                }
            }
        }
        self.layout_dirty = true;
        self.redraw_needed = true;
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

    fn render_now(&mut self) {
        let animating = self.is_animating();
        let Some(ws) = &mut self.window_state else {
            return;
        };
        let scale = ws.window.scale_factor() as f32;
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
                .focus
                .hovered_test_id
                .as_deref()
                .is_some_and(|id| id.starts_with("orbit-bot-"));
            let flow = if hovering_bot { 0.15 } else { 1.0 };
            self.orbit_time_sec += dt * flow;
        }
        let time_sec = if animating {
            self.orbit_time_sec
        } else {
            self.started_at.elapsed().as_secs_f32()
        };

        if animating
            && !self.layout_dirty
            && !self.last_frame.paint_list.commands.is_empty()
            && self.advance_orbit_in_place(time_sec)
        {
            self.layout_dirty = true;
        }

        if self.layout_dirty || self.last_frame.paint_list.commands.is_empty() {
            match self.views.render_hot(
                &self.state,
                &tokens,
                viewport,
                self.state.view_mode,
                time_sec,
                &self.focus,
                &self.fonts,
            ) {
                Ok(frame) => {
                    self.last_frame = frame;
                    self.layout_dirty = false;
                    if animating {
                        let _ = self.advance_orbit_in_place(time_sec);
                    }
                    if animating && self.pointer_pos.x >= 0.0 && self.pointer_pos.y >= 0.0 {
                        let hit = self.last_frame.hit_test(self.pointer_pos);
                        let next_hover = hit.and_then(|h| h.test_id.clone());
                        let cursor = hit.map(|h| h.cursor).unwrap_or_default();
                        if cursor != self.last_cursor {
                            self.last_cursor = cursor;
                            if let Some(ws) = &self.window_state {
                                ws.window.set_cursor(map_cursor(cursor));
                            }
                        }
                        self.focus.hovered_test_id = next_hover;
                    }
                }
                Err(err) => {
                    tracing::error!("view render error: {err}");
                    return;
                }
            }
        }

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
}

impl ApplicationHandler for RogerAppHandler {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window_state.is_some() {
            return;
        }
        let dark_mode = matches!(self.state.theme, roger_core::ThemeMode::Dark);
        let role = WindowRole::from(self.state.view_mode);
        let config = match role {
            WindowRole::Main => WindowConfig::main_default(dark_mode),
            WindowRole::QuickEntry => WindowConfig::quick_entry_default(dark_mode),
        };
        let attrs = window_attributes(&config);
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                tracing::error!("failed to create window: {err}");
                event_loop.exit();
                return;
            }
        };
        let _ = configure_macos_window(&window, &config);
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
        });
        self.refresh_frame_interval();
        self.next_anim_frame = Instant::now() + self.frame_interval;
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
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
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self
                    .window_state
                    .as_ref()
                    .map(|ws| ws.window.scale_factor() as f32)
                    .unwrap_or(1.0);
                self.pointer_pos = Point::new(position.x as f32 / scale, position.y as f32 / scale);
                let hit = self.last_frame.hit_test(self.pointer_pos);
                let next_hover = hit.and_then(|h| h.test_id.clone());
                let cursor = hit.map(|h| h.cursor).unwrap_or_default();
                if cursor != self.last_cursor {
                    self.last_cursor = cursor;
                    if let Some(ws) = &self.window_state {
                        ws.window.set_cursor(map_cursor(cursor));
                    }
                }
                if next_hover != self.focus.hovered_test_id {
                    let prev_non_visual = matches!(
                        self.focus.hovered_test_id.as_deref(),
                        None | Some("orbit-ambient") | Some("orchestrator-stage") | Some("roger-window")
                    );
                    let next_non_visual = matches!(
                        next_hover.as_deref(),
                        None | Some("orbit-ambient") | Some("orchestrator-stage") | Some("roger-window")
                    );
                    self.focus.hovered_test_id = next_hover;
                    if !(prev_non_visual && next_non_visual) {
                        self.mark_dirty();
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let in_titlebar_drag = self.state.view_mode == ViewMode::Main
                    && self.pointer_pos.y >= 0.0
                    && self.pointer_pos.y <= 44.0
                    && self.pointer_pos.x >= 76.0
                    && self.state.inspector_task_id.is_none()
                    && !self.state.settings_open
                    && !self.state.setup_open;
                if let Some(hit) = self.last_frame.hit_test(self.pointer_pos).cloned() {
                    if hit.focusable {
                        self.focus.focused_test_id = hit.test_id.clone();
                    }
                    if let Some(action) = hit.action {
                        self.dispatch_action(action);
                        self.mark_dirty();
                    } else if in_titlebar_drag {
                        if let Some(ws) = &self.window_state {
                            let _ = ws.window.drag_window();
                        }
                    } else {
                        self.mark_dirty();
                    }
                } else if in_titlebar_drag {
                    if let Some(ws) = &self.window_state {
                        let _ = ws.window.drag_window();
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let (key, mods) = map_winit_key(&event.logical_key, self.modifiers);
                if mods.cmd {
                    match key {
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
                        Some(KeyCode::Left)
                            if self.focus.focused_test_id.as_deref() != Some("launcher-input") =>
                        {
                            self.dispatch_action(UiAction::PrevDeckCard);
                        }
                        Some(KeyCode::Right)
                            if self.focus.focused_test_id.as_deref() != Some("launcher-input") =>
                        {
                            self.dispatch_action(UiAction::NextDeckCard);
                        }
                        Some(KeyCode::Escape) => {
                            self.focus.focused_test_id = None;
                            self.dispatch_action(UiAction::CloseOverlay);
                        }
                        _ => {
                            if let Some(txt) = &event.text {
                                if !txt.is_empty() && !txt.chars().all(|c| c.is_control()) {
                                    self.dispatch_action(UiAction::TypeText(txt.to_string()));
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
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let dirty = self.drain_live_events() || self.check_hot_reload();
        if self.is_animating() {
            let now = Instant::now();
            if now >= self.next_anim_frame {
                self.redraw_needed = true;
                let next = self.next_anim_frame + self.frame_interval;
                self.next_anim_frame = if next <= now {
                    now + self.frame_interval
                } else {
                    next
                };
            }
            if dirty || self.redraw_needed {
                if let Some(ws) = &self.window_state {
                    ws.window.request_redraw();
                }
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_anim_frame));
        } else {
            if dirty || self.redraw_needed {
                if let Some(ws) = &self.window_state {
                    ws.window.request_redraw();
                }
            }
            if self.live_client.is_some() {
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(500),
                ));
            } else {
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }
}

pub fn run_gui(opts: GuiLaunchOptions) -> Result<()> {
    let event_loop = EventLoop::new()?;
    let mut handler = RogerAppHandler::new(opts);
    event_loop.run_app(&mut handler)?;
    Ok(())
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
}
