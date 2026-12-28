use super::effects::EventReplay;
use super::native::NativeRequest;
use super::{
    AppUserEvent, LayoutCause, RogerAppHandler, LIVE_LAYOUT_INTERVAL, PULSE_INTERVAL,
    STREAM_COALESCE_INTERVAL,
};
use roger_core::{
    CanvasMode, FrameOutput, HitRegion, InputEvent, KeyCode, LayerKind, Modifiers, Point,
    PointerButton, Role, ShellAction, UiAction, ViewMode,
};
use roger_shell::{
    hide_macos_application, layout_macos_traffic_lights, macos_double_click_interval,
    minimize_macos_window, perform_macos_titlebar_double_click, toggle_macos_fullscreen,
    A11yWindowEvent,
};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::WindowId;

const TITLEBAR_DOUBLE_CLICK_DISTANCE: f32 = 5.0;
const TITLEBAR_TRAFFIC_LIGHT_CLEARANCE: f32 = 76.0;

impl ApplicationHandler<AppUserEvent> for RogerAppHandler {
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: AppUserEvent) {
        match event {
            AppUserEvent::Wake => {
                if self.drain_live_events() | self.check_hot_reload() {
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
                self.mark_dirty(LayoutCause::Input);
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
                    self.mark_dirty(LayoutCause::Window);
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
                        self.layout_due.mark(LayoutCause::Window);
                        self.redraw_needed = true;
                        ws.window.request_redraw();
                    }
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                self.refresh_frame_interval();
                self.mark_dirty(LayoutCause::Window);
            }
            WindowEvent::CursorMoved { .. } => {
                let at = self.input.pointer();
                if let Some(origin) = self.titlebar_drag_origin {
                    if (at.x - origin.x).hypot(at.y - origin.y) >= TITLEBAR_DOUBLE_CLICK_DISTANCE {
                        self.titlebar_drag_origin = None;
                        self.last_titlebar_click = None;
                        if self.input.ui.pressed_test_id.is_some() {
                            self.mark_dirty(LayoutCause::Input);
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
                self.mark_dirty(LayoutCause::Input);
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
                let at = self.input.pointer();
                if pressed && self.layout_due.is_due() && self.last_viewport.width > 0.0 {
                    self.layout_now(self.view_time());
                }
                let in_empty_titlebar = pressed
                    && self.state.view_mode == ViewMode::Main
                    && !self.state.settings_open
                    && !self.state.setup_open
                    && is_empty_titlebar_hit(&self.last_frame, at);
                let handled = self.send_input(input);
                if opens_menu && !handled {
                    self.native_requests.push(NativeRequest::ContextMenu);
                    self.mark_dirty(LayoutCause::Input);
                }
                if !pressed {
                    return;
                }
                if !in_empty_titlebar {
                    self.last_titlebar_click = None;
                    self.mark_dirty(LayoutCause::Input);
                    return;
                }
                let now = Instant::now();
                let threshold = macos_double_click_interval();
                if is_titlebar_double_click(self.last_titlebar_click, now, at, threshold) {
                    self.last_titlebar_click = None;
                    if self.input.ui.pressed_test_id.is_some() {
                        self.mark_dirty(LayoutCause::Input);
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
                    self.mark_dirty(LayoutCause::Input);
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
                self.mark_dirty(LayoutCause::Input);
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
        let dirty = self.drain_live_events() | self.check_hot_reload();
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
            self.layout_due.mark_if(gliding, LayoutCause::Glide);
            let next = self.next_anim_frame + self.frame_interval;
            self.next_anim_frame = if next <= now {
                now + self.frame_interval
            } else {
                next
            };
        }
        if self.stream_dirty && now >= self.next_stream_draw {
            self.stream_dirty = false;
            self.layout_due.mark(LayoutCause::Stream);
            self.redraw_needed = true;
            self.next_stream_draw = now + STREAM_COALESCE_INTERVAL;
        }
        if pulsing && now >= self.next_pulse_frame {
            self.redraw_needed = true;
            let stale = now.duration_since(self.last_layout_at) >= LIVE_LAYOUT_INTERVAL;
            self.layout_due.mark_if(stale, LayoutCause::Pulse);
            self.next_pulse_frame = now + PULSE_INTERVAL;
        }
        let tooltip = self.input.ui.next_tooltip(&self.last_frame);
        let blink = self.input.ui.next_blink(&self.last_frame);
        let due = |at: Option<f64>| at.is_some_and(|at| at <= self.input.now());
        self.layout_due.mark_if(due(tooltip), LayoutCause::Tooltip);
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
            .chain(self.replay.as_ref().and_then(EventReplay::wakes_at))
            .chain(hot_reload)
            .chain(file_poll)
            .chain(self.next_tick_in().map(|wait| now + wait))
            // why: anything already due has asked for a redraw; waiting for a past time would spin.
            .filter(|at| *at > now)
            .min();
        event_loop.set_control_flow(wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

fn is_empty_titlebar_hit(frame: &FrameOutput, at: Point) -> bool {
    if at.x < TITLEBAR_TRAFFIC_LIGHT_CLEARANCE {
        return false;
    }
    if frame
        .interaction
        .layers
        .iter()
        .any(|layer| matches!(layer.kind, LayerKind::Modal | LayerKind::Popover))
    {
        return false;
    }
    let Some(bar) = frame.hit_regions.iter().rev().find(|region| {
        matches!(
            region.test_id.as_deref(),
            Some("titlebar" | "inspector-header")
        )
    }) else {
        return false;
    };
    if !bar.bounds.contains(at) {
        return false;
    }
    !frame
        .hit_regions
        .iter()
        .filter(|region| region.bounds.contains(at))
        .any(|region| is_interactive_titlebar_region(frame, region))
}

fn is_interactive_titlebar_region(frame: &FrameOutput, region: &HitRegion) -> bool {
    if region.action.is_some() || region.focusable {
        return true;
    }
    if region
        .test_id
        .as_deref()
        .is_some_and(|id| id == "dev-capture-pill" || id == "toast-stack")
    {
        return true;
    }
    if frame.ui_tree.get(region.node_id).is_some_and(|node| {
        matches!(
            node.role,
            Role::Button
                | Role::Tab
                | Role::TextBox
                | Role::Switch
                | Role::MenuItem
                | Role::CheckBox
        )
    }) {
        return true;
    }
    if frame
        .interaction
        .text_regions
        .iter()
        .any(|text| text.span.contains(region.node_id))
    {
        return true;
    }
    frame.interaction.gestures.iter().any(|gesture| {
        gesture.span.contains(region.node_id)
            && (gesture.gestures.on_double_click.is_some()
                || gesture.gestures.on_shift_click.is_some()
                || gesture.gestures.drag.is_some())
    })
}

fn is_titlebar_double_click(
    last_click: Option<(Instant, Point)>,
    now: Instant,
    pos: Point,
    interval: Duration,
) -> bool {
    let Some((prev_time, prev_pos)) = last_click else {
        return false;
    };
    now.saturating_duration_since(prev_time) <= interval
        && (pos.x - prev_pos.x).hypot(pos.y - prev_pos.y) <= TITLEBAR_DOUBLE_CLICK_DISTANCE
}

fn button_navigation(button: MouseButton) -> Option<ShellAction> {
    match button {
        MouseButton::Back => Some(ShellAction::NavigateBack),
        MouseButton::Forward => Some(ShellAction::NavigateForward),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn titlebar_hit_allows_empty_bar_and_blocks_controls_and_modals() {
        use roger_core::{CaptureState, CaptureStatus, NativeEvent, Size, ThemeMode, AccentName};

        let render = |state: &roger_state::AppState| {
            let tokens = roger_tokens::TokenStore::embedded()
                .resolve(ThemeMode::Dark, AccentName::Indigo);
            let fonts = roger_text::FontEngine::new();
            let ui = roger_kit::Interaction::default();
            roger_views::render_view_with(
                state,
                &tokens,
                Size::new(1280.0, 820.0),
                ViewMode::Main,
                0.0,
                &ui,
                1,
                &fonts,
            )
        };
        let center_of = |frame: &FrameOutput, id: &str| {
            let bounds = frame.ui_tree.find_by_test_id(id).unwrap().bounds;
            Point::new(bounds.x + bounds.width * 0.5, bounds.y + bounds.height * 0.5)
        };

        let mut state = roger_state::AppState::demo();
        state.dev_mode = true;
        state.canvas_mode = CanvasMode::Orbit25;
        let frame = render(&state);
        assert!(is_empty_titlebar_hit(&frame, Point::new(500.0, 22.0)));
        assert!(!is_empty_titlebar_hit(&frame, Point::new(30.0, 22.0)));
        assert!(!is_empty_titlebar_hit(&frame, Point::new(500.0, 80.0)));
        assert!(!is_empty_titlebar_hit(&frame, center_of(&frame, "dev-capture-pill")));
        assert!(!is_empty_titlebar_hit(&frame, center_of(&frame, "dev-capture-screenshot")));
        assert!(!is_empty_titlebar_hit(&frame, center_of(&frame, "dev-capture-record")));

        state.apply_native_event(NativeEvent::Capture(CaptureStatus {
            state: CaptureState::Encoding,
            started_at_ms: None,
            max_duration_secs: 60,
        }));
        let encoding_frame = render(&state);
        assert!(!is_empty_titlebar_hit(
            &encoding_frame,
            center_of(&encoding_frame, "dev-capture-screenshot")
        ));
        assert!(!is_empty_titlebar_hit(
            &encoding_frame,
            center_of(&encoding_frame, "dev-capture-record")
        ));

        state.apply_native_event(NativeEvent::Capture(CaptureStatus::default()));
        let mut settings_state = state.clone();
        settings_state.settings_open = true;
        assert!(!is_empty_titlebar_hit(&render(&settings_state), Point::new(500.0, 22.0)));

        let mut inspector_state = state;
        inspector_state.inspector_task_id = Some(inspector_state.tasks[0].id.clone());
        let inspector_frame = render(&inspector_state);
        assert!(!is_empty_titlebar_hit(
            &inspector_frame,
            center_of(&inspector_frame, "inspector-close")
        ));
        assert!(!is_empty_titlebar_hit(
            &inspector_frame,
            center_of(&inspector_frame, "inspector-tab-activity")
        ));
        assert!(!is_empty_titlebar_hit(
            &inspector_frame,
            center_of(&inspector_frame, "dev-capture-pill")
        ));
        let header_bounds = inspector_frame
            .ui_tree
            .find_by_test_id("inspector-header")
            .unwrap()
            .bounds;
        let tab_bounds = inspector_frame
            .ui_tree
            .find_by_test_id("inspector-tab-activity")
            .unwrap()
            .bounds;
        let y = header_bounds.y + header_bounds.height * 0.5;
        let empty_x = (tab_bounds.right() as i32..header_bounds.right() as i32)
            .step_by(8)
            .map(|x| x as f32)
            .find(|&x| {
                let pt = Point::new(x, y);
                !inspector_frame
                    .hit_regions
                    .iter()
                    .filter(|r| r.bounds.contains(pt))
                    .any(|r| is_interactive_titlebar_region(&inspector_frame, r))
            })
            .expect("expected empty area in inspector-header");
        assert!(is_empty_titlebar_hit(&inspector_frame, Point::new(empty_x, y)));
    }
}
