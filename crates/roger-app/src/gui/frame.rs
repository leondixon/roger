use super::{images, LayoutCause, LayoutDue, RogerAppHandler};
use roger_core::{
    compute_orbit_scene, CanvasMode, CanvasStyle, Color, PaintCommand, Rect, Role, Size,
    UiCommand, UiTree, ViewMode, QUIET_PACE, ROBOT_TICK_MS,
};
use roger_gpu::wgpu;
use roger_kit::interaction::cursor_at;
use roger_shell::{map_cursor, spelling};
use roger_state::clock::now_ms;
use roger_state::features::shell::InlineAlert;
use std::collections::HashMap;
use std::time::{Duration, Instant};

// why: orbit and spinners drift slowly, so drawing them at a 120 Hz refresh spent a third of a core for no visible gain.
const AMBIENT_FRAME_INTERVAL: Duration = Duration::from_nanos(33_333_333);

pub(super) fn frame_interval_for_refresh(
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

impl RogerAppHandler {
    pub(super) fn orbit_is_animating(&self) -> bool {
        orbit_moves(
            self.state.orbit_visible() && !self.state.inspector_open(),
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

    fn has_visible_fast_pulse(&self) -> bool {
        self.last_frame.interaction.live.iter().any(|live| {
            matches!(
                live.motion,
                roger_core::LiveMotion::Pulse(wave) if wave.radians_per_sec >= 5.0
            ) || matches!(live.motion, roger_core::LiveMotion::Bounce(_))
        })
    }

    fn spinner_is_animating(&self) -> bool {
        orbit_moves(
            self.has_visible_spinner() || self.has_visible_fast_pulse(),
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

    pub(super) fn task_visible_on_screen(&self, task_id: &str) -> bool {
        if self.state.inspector_open() {
            return false;
        }
        if self.state.canvas_mode == CanvasMode::Orbit25 || !self.state.threads_dock_expanded {
            return true;
        }
        let row_id = format!("task-row-{task_id}");
        self.has_visible_hit_id(&row_id) || self.shows_card_of(task_id)
    }

    fn shows_card_of(&self, task_id: &str) -> bool {
        self.state.canvas_mode == CanvasMode::Cards
            && self
                .state
                .selected_deck_card()
                .is_some_and(|card| card.task_ids().any(|id| id == task_id))
    }

    fn has_live_pulse(&self) -> bool {
        if self.last_frame.interaction.live.iter().any(|live| {
            matches!(
                live.motion,
                roger_core::LiveMotion::Pulse(_) | roger_core::LiveMotion::Bounce(_)
            )
        }) {
            return true;
        }
        if self.state.inspector_open() {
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
                && (self.has_visible_hit_id(&format!("task-row-{}", t.id))
                    || self.shows_card_of(&t.id))
        })
    }

    pub(super) fn pulse_is_animating(&self) -> bool {
        orbit_moves(
            self.has_live_pulse(),
            self.input.ui.motion.reduced,
            self.window_focused && !self.window_occluded,
        )
    }

    pub(super) fn is_animating(&self) -> bool {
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

    pub(super) fn animation_interval(&self, gliding: bool) -> Duration {
        if gliding || self.fps_override.is_some() {
            return self.frame_interval;
        }
        self.frame_interval.max(AMBIENT_FRAME_INTERVAL)
    }

    pub(super) fn refresh_frame_interval(&mut self) {
        let mhz = self
            .window_state
            .as_ref()
            .and_then(|ws| ws.window.current_monitor())
            .and_then(|m| m.refresh_rate_millihertz());
        self.frame_interval = frame_interval_for_refresh(self.fps_override, mhz);
    }

    fn advance_orbit_in_place(&mut self, time_sec: f32) -> bool {
        let orbit = self.last_frame.paint_list.commands.iter_mut().find_map(|cmd| {
            let PaintCommand::Orbit25 {
                bounds,
                time_sec: cmd_time,
                scene,
                ..
            } = cmd
            else {
                return None;
            };
            *cmd_time = time_sec;
            scene.parallax = self.orbit_parallax;
            scene.beat_tick = wall_beat_tick(now_ms());
            let stage = Rect::new(0.0, 0.0, bounds.width, bounds.height);
            Some((*bounds, compute_orbit_scene(stage, time_sec, scene), &*scene))
        });
        let Some((bounds, orbit, params)) = orbit else {
            return true;
        };

        // why: planet names and the tip of a pointed-at bot are laid out, so they follow by the pixel.
        let anchors = orbit
            .planets
            .iter()
            .map(|p| (p.x, p.y))
            .chain(orbit.bots.iter().filter(|b| b.hovered).map(|b| (b.x, b.y)));
        let positions: Vec<(i32, i32)> = anchors
            .map(|(x, y)| (x.round() as i32, y.round() as i32))
            .collect();
        if positions != self.last_orbit_pos {
            self.last_orbit_pos = positions;
            return true;
        }

        let bots: HashMap<&str, _> = orbit
            .bots
            .iter()
            .map(|bot| (params.bots[bot.input_idx].task_id.as_str(), bot))
            .collect();
        for region in &mut self.last_frame.hit_regions {
            let Some(id) = region.test_id.as_deref() else {
                continue;
            };
            let spot = if let Some(index) = id.strip_prefix("orbit-planet-") {
                index
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| orbit.planets.get(index))
                    .map(|p| (p.x, p.y, (p.radius_px * 2.0 + 8.0).max(28.0)))
            } else {
                id.strip_prefix("orbit-bot-")
                    .and_then(|task_id| bots.get(task_id))
                    .map(|b| (b.x, b.y, b.hit_size))
            };
            if let Some((x, y, size)) = spot {
                let hx = (x - size * 0.5).clamp(4.0, (bounds.width - size - 4.0).max(4.0));
                let hy = (y - size * 0.5).clamp(4.0, (bounds.height - size - 4.0).max(4.0));
                region.bounds = Rect::new(bounds.x + hx, bounds.y + hy, size, size);
            }
        }
        self.hover_is_stale()
    }

    fn hover_is_stale(&self) -> bool {
        let ui = &self.input.ui;
        if ui.has_active_capture() {
            return false;
        }
        ui.pointer().is_some_and(|at| {
            let under = self.last_frame.hit_test(at).and_then(|hit| hit.test_id.as_deref());
            under != ui.focus.hovered_test_id.as_deref()
        })
    }

    pub(super) fn layout_now(&mut self, time_sec: f32) -> bool {
        let layout_start = Instant::now();
        let due = self.layout_due;
        let mut view_passes = 0;
        self.check_live_spelling();
        // why: focus moving during layout can change the state, which then needs one more pass.
        for _ in 0..3 {
            let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
            self.input.ui.advance(self.input.now());
            let (views, state, fonts, viewport) =
                (&self.views, &self.state, &self.fonts, self.last_viewport);
            let settled = self.input.ui.settle_with_text(&tokens, fonts, |ui| {
                view_passes += 1;
                views.render_hot(state, &tokens, viewport, state.view_mode, time_sec, ui, fonts)
            });
            match settled {
                Ok(frame) => self.last_frame = frame,
                Err(err) => {
                    tracing::error!("view render error: {err}");
                    return false;
                }
            }
            self.layout_due = LayoutDue::default();
            self.check_spelling();
            let quick_entry = self.state.view_mode == ViewMode::QuickEntry;
            if quick_entry && self.input.ui.focus.focused_test_id.is_none() {
                let id = "launcher-input".to_string();
                self.input
                    .ui
                    .command(UiCommand::Focus { id }, &self.last_frame);
                self.layout_due.mark(LayoutCause::Focus);
            }
            let focused = self.input.ui.focus.focused_test_id.as_deref();
            let terminals = self
                .state
                .terminal_sync(&self.last_frame, focused, &self.fonts);
            for action in self.input.ui.take_actions().into_iter().chain(terminals) {
                self.dispatch_action(action);
            }
            if !self.layout_due.is_due() {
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
        self.last_layout_at = Instant::now();
        self.last_layout_ms = layout_start.elapsed().as_secs_f64() * 1000.0;
        self.layout_stats.record(due, view_passes, self.last_layout_ms);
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
            self.layout_due.mark_if(!found.is_empty(), LayoutCause::Spelling);
            let (id, text) = (id.to_string(), text.to_string());
            self.input.ui.set_misspelled(&id, &text, found);
        }
    }

    pub(super) fn report_failed_images(&mut self) {
        let failed = std::mem::take(&mut *self.failed_images.lock().expect("no holder can panic"));
        for source in failed {
            self.state.report_media_failure(&source);
        }
    }

    fn report_inline_errors(&mut self) {
        if !self.state.dev_backend_status.enabled {
            return;
        }
        let alerts = inline_errors(
            &self.last_frame.ui_tree,
            self.state.inspector_task_id.as_deref(),
        );
        self.state.report_alerts(alerts);
    }

    pub(super) fn sync_cursor(&mut self) {
        let cursor = cursor_at(&self.last_frame, self.input.pointer());
        if cursor != self.last_cursor {
            self.last_cursor = cursor;
            if let Some(ws) = &self.window_state {
                ws.window.set_cursor(map_cursor(cursor));
            }
        }
    }

    pub(super) fn view_time(&self) -> f32 {
        // why: a paused orbit must stay where it stopped, not jump to the wall clock.
        if self.state.view_mode == ViewMode::Main {
            self.orbit_time_sec
        } else {
            self.started_at.elapsed().as_secs_f32()
        }
    }

    pub(super) fn render_now(&mut self) {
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
                self.layout_due.mark(LayoutCause::Window);
            }
            let viewport = Size::new(phys.width as f32 / scale, phys.height as f32 / scale);
            (viewport, scale)
        };
        if viewport != self.last_viewport {
            self.last_viewport = viewport;
            self.layout_due.mark(LayoutCause::Window);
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
            && !self.layout_due.is_due()
            && !self.last_frame.paint_list.commands.is_empty()
            && self.advance_orbit_in_place(time_sec)
        {
            self.layout_due.mark(LayoutCause::Orbit);
        }

        if self.layout_due.is_due() || self.last_frame.paint_list.commands.is_empty() {
            if !self.layout_now(time_sec) {
                return;
            }
        } else {
            self.input.ui.advance(self.input.now());
            self.input.ui.blink(&mut self.last_frame, &tokens);
            if spinner_animating {
                self.advance_spinners_in_place();
            }
            if !self.input.ui.motion.reduced {
                let now = self.input.ui.motion.now() as f32;
                self.last_frame.repaint_live(now);
                self.last_frame.repaint_robots(now);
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
            self.mark_dirty(LayoutCause::Action);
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
}

fn is_non_error_alert(node: &roger_core::SemanticNode) -> bool {
    let id = node.test_id.as_deref().unwrap_or_default();
    if id.starts_with("toast")
        || id.starts_with("worker-update-error-")
        || id.starts_with("worker-last-error-")
        || id.starts_with("worker-origin-error-")
        || id.starts_with("worker-load-reason-")
        || id.starts_with("form-invalid-")
        || id.ends_with(":discard")
        || id.contains("-confirm-")
        || matches!(
            id,
            "project-remove-question"
                | "launcher-secret-notice"
                | "launcher-hub-away"
                | "appr-unconfirmed"
                | "review-warning"
                | "linear-notice"
                | "version-mismatch-banner"
        )
    {
        return true;
    }
    if node.label == "Unmerged side-chat edits" {
        return true;
    }
    node.test_id.is_none()
        && ["Note: ", "Tip: ", "Important: ", "Warning: ", "Caution: "]
            .iter()
            .any(|prefix| node.label.starts_with(prefix))
}

fn failed_body_task_id(
    tree: &UiTree,
    parents: &HashMap<roger_core::NodeId, roger_core::NodeId>,
    mut id: roger_core::NodeId,
) -> Option<String> {
    while let Some(&parent_id) = parents.get(&id) {
        if let Some(parent) = tree.get(parent_id) {
            if let Some(task_id) = parent
                .test_id
                .as_deref()
                .and_then(|tid| tid.strip_prefix("failed-body-"))
                .filter(|tid| !tid.is_empty())
            {
                return Some(task_id.to_string());
            }
        }
        id = parent_id;
    }
    None
}

fn inline_errors(tree: &UiTree, inspector_task_id: Option<&str>) -> Vec<InlineAlert> {
    let mut parents = None;
    tree.nodes
        .iter()
        .filter(|node| node.role == Role::Alert && !is_non_error_alert(node))
        .filter_map(|node| {
            let mut said = node.label.clone();
            let mut waiting = node.children.clone();
            while let Some(child) = waiting.pop().and_then(|id| tree.get(id)) {
                if child.role == Role::Button {
                    continue;
                }
                if !child.label.is_empty() && !said.contains(&child.label) {
                    said = format!("{said} {}", child.label);
                }
                waiting.extend(child.children.iter().rev());
            }
            let message = said.trim().to_string();
            if message.is_empty() {
                return None;
            }
            let task_id = match node.test_id.as_deref() {
                Some("failed-card-error") => {
                    let map = parents.get_or_insert_with(|| {
                        let mut map = HashMap::new();
                        for parent in &tree.nodes {
                            for &child in &parent.children {
                                map.insert(child, parent.id);
                            }
                        }
                        map
                    });
                    failed_body_task_id(tree, map, node.id)
                }
                Some("inspector-failure") => inspector_task_id.map(str::to_string),
                _ => None,
            };
            Some(InlineAlert { message, task_id })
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
    fn the_orbit_only_moves_when_someone_can_see_it_and_wants_motion() {
        assert!(orbit_moves(true, false, true));
        assert!(!orbit_moves(false, false, true));
        assert!(!orbit_moves(true, true, true));
        assert!(!orbit_moves(true, false, false));

        let mut state = roger_state::AppState::demo();
        assert!(state.orbit_visible());

        state.canvas_mode = CanvasMode::Cards;
        state.canvas_style = CanvasStyle::Orbit25;
        assert!(state.orbit_visible());

        state.canvas_style = CanvasStyle::Orbit25Light;
        assert!(state.orbit_visible());

        state.canvas_style = CanvasStyle::Classic;
        assert!(!state.orbit_visible());

        state.canvas_mode = CanvasMode::Orbit25;
        state.prefs.plain_view = true;
        assert!(!state.orbit_visible());

        state.prefs.plain_view = false;
        state.view_mode = ViewMode::QuickEntry;
        assert!(!state.orbit_visible());
    }

    #[test]
    fn markdown_callouts_are_not_reported_as_inline_errors() {
        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.projects = vec![roger_protocol::Project {
            id: "p1".into(),
            name: "Orchard".into(),
            ticket_prefix: "ORC".into(),
            ..Default::default()
        }];
        state.tasks = vec![roger_protocol::OrchTask {
            id: "otask_1".into(),
            ticket_number: 1,
            title: "Verify callouts".into(),
            status: roger_protocol::OrchTaskStatus::NeedsDecision,
            project_id: Some("p1".into()),
            work_stage: "plan".into(),
            ..Default::default()
        }];
        state.decisions = vec![roger_protocol::OrchDecision {
            id: "odec_1".into(),
            task_id: "otask_1".into(),
            kind: "decision".into(),
            title: "Verify callouts".into(),
            summary: concat!(
                "> [!NOTE]\n> Worktree has no node_modules.\n\n",
                "> [!TIP]\n> Run headless tests.\n\n",
                "> [!IMPORTANT]\n> Keep roles semantic.\n\n",
                "> [!WARNING]\n> Check accessibility.\n\n",
                "> [!CAUTION]\n> Avoid live alert roles for static prose."
            )
            .into(),
            status: "pending".into(),
            ..Default::default()
        }];
        state.apply_action(roger_core::UiAction::SetCanvasMode(CanvasMode::Cards));

        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let frame = roger_views::render_view_with(
            &state,
            &tokens,
            Size::new(1280.0, 820.0),
            ViewMode::Main,
            0.0,
            &ui,
            1,
            &fonts,
        );

        let labels: Vec<&str> = frame
            .ui_tree
            .nodes
            .iter()
            .map(|node| node.label.as_str())
            .collect();
        for prefix in ["Note:", "Tip:", "Important:", "Warning:", "Caution:"] {
            assert!(
                labels.iter().any(|label| label.starts_with(prefix)),
                "expected rendered callout starting with {prefix} in {labels:?}"
            );
        }
        assert_eq!(inline_errors(&frame.ui_tree, None), Vec::<InlineAlert>::new());

        state.connection = roger_state::ConnectionStatus::Offline("Backend unreachable".into());
        let error_frame = roger_views::render_view_with(
            &state,
            &tokens,
            Size::new(1280.0, 820.0),
            ViewMode::Main,
            0.0,
            &ui,
            1,
            &fonts,
        );
        let errors = inline_errors(&error_frame.ui_tree, None);
        assert!(
            errors.iter().any(|alert| alert.message.contains("Backend unreachable")),
            "expected real alert banner to be reported, got {errors:?}"
        );
    }

    #[test]
    fn merge_recovery_bars_are_not_reported_as_inline_errors() {
        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.projects = vec![roger_protocol::Project {
            id: "p1".into(),
            name: "Orchard".into(),
            ticket_prefix: "ORC".into(),
            default_use_worktree: true,
            ..Default::default()
        }];
        state.tasks = vec![roger_protocol::OrchTask {
            id: "otask_1".into(),
            ticket_number: 1,
            title: "Merge recovery".into(),
            status: roger_protocol::OrchTaskStatus::Completed,
            project_id: Some("p1".into()),
            changed_code: true,
            branch: Some("roger/merge-recovery".into()),
            base_branch: Some("main".into()),
            merge_blocker: Some(roger_protocol::MergeBlockerInfo {
                code: roger_protocol::MergeBlockerCode::MergeConflict,
                summary: "Conflicts with main".into(),
                base_branch: Some("main".into()),
                files: vec![roger_protocol::MergeBlockerFile {
                    path: "crates/roger-kit/src/rich.rs".into(),
                    status: "U".into(),
                }],
                total_files: 1,
                ..Default::default()
            }),
            ..Default::default()
        }];
        state.apply_action(roger_core::UiAction::SetCanvasMode(CanvasMode::Cards));

        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let frame = roger_views::render_view_with(
            &state,
            &tokens,
            Size::new(1280.0, 820.0),
            ViewMode::Main,
            0.0,
            &ui,
            1,
            &fonts,
        );

        let blocker = frame.ui_tree.find_by_test_id("review-blocker").unwrap();
        assert_eq!(blocker.role, Role::Status);
        assert_eq!(inline_errors(&frame.ui_tree, None), Vec::<InlineAlert>::new());

        state.tasks[0].merge_blocker = None;
        state.tasks[0].merge_push_error = Some("! [rejected] main -> main (fetch first)".into());
        let push_frame = roger_views::render_view_with(
            &state,
            &tokens,
            Size::new(1280.0, 820.0),
            ViewMode::Main,
            0.0,
            &ui,
            1,
            &fonts,
        );

        let push_bar = push_frame
            .ui_tree
            .find_by_test_id("review-push-recovery")
            .unwrap();
        assert_eq!(push_bar.role, Role::Status);
        assert_eq!(inline_errors(&push_frame.ui_tree, None), Vec::<InlineAlert>::new());
    }

    #[test]
    fn non_danger_inspector_banners_are_not_reported_as_inline_errors() {
        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.projects = vec![roger_protocol::Project {
            id: "p1".into(),
            name: "Orchard".into(),
            ticket_prefix: "ORC".into(),
            ..Default::default()
        }];
        state.tasks = vec![roger_protocol::OrchTask {
            id: "otask_1".into(),
            ticket_number: 1,
            title: "Resumed task".into(),
            status: roger_protocol::OrchTaskStatus::Running,
            project_id: Some("p1".into()),
            auto_resumed_at: Some("2026-12-27T19:45:00Z".into()),
            ..Default::default()
        }];
        state.apply_action(roger_core::UiAction::OpenThreadCard("otask_1".into()));

        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let render = |state: &roger_state::AppState| {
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

        let resumed_frame = render(&state);
        let resumed_banner = resumed_frame
            .ui_tree
            .find_by_test_id("card-merge")
            .unwrap();
        assert_eq!(resumed_banner.label, "Resumed after restart");
        assert_eq!(resumed_banner.role, Role::Status);
        assert_eq!(
            inline_errors(&resumed_frame.ui_tree, state.inspector_task_id.as_deref()),
            Vec::<InlineAlert>::new()
        );

        state.tasks[0].status = roger_protocol::OrchTaskStatus::Failed;
        state.tasks[0].error = Some("Worker crashed unexpectedly".into());
        state.apply_action(roger_core::UiAction::OpenInspector {
            task_id: "otask_1".into(),
            tab: roger_core::InspectorTab::Diff,
        });
        let failed_frame = render(&state);
        let failure_banner = failed_frame
            .ui_tree
            .find_by_test_id("inspector-failure")
            .unwrap();
        assert_eq!(failure_banner.role, Role::Alert);
        let errors = inline_errors(&failed_frame.ui_tree, state.inspector_task_id.as_deref());
        assert!(
            errors.iter().any(|alert| {
                alert.message.contains("Worker crashed unexpectedly")
                    && alert.task_id.as_deref() == Some("otask_1")
            }),
            "expected danger banner to be reported as an inline error, got {errors:?}"
        );
    }

    #[test]
    fn setup_status_messages_are_not_reported_as_inline_errors() {
        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let render = |state: &roger_state::AppState| {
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

        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.apply_action(roger_core::UiAction::OpenSetup(
            roger_core::SetupStep::Engines,
        ));

        let checking_frame = render(&state);
        let checking = checking_frame
            .ui_tree
            .find_by_label("Checking this Mac…")
            .unwrap();
        assert_eq!(checking.role, Role::Status);
        assert_eq!(inline_errors(&checking_frame.ui_tree, None), Vec::<InlineAlert>::new());

        let mut demo = roger_state::AppState::demo();
        demo.setup_open = true;
        let demo_frame = render(&demo);
        let unavailable = demo_frame
            .ui_tree
            .find_by_label("Setup isn't available in the demo.")
            .unwrap();
        assert_eq!(unavailable.role, Role::Status);
        assert_eq!(inline_errors(&demo_frame.ui_tree, None), Vec::<InlineAlert>::new());

        state.apply_failure(
            &roger_protocol::ApiCommand::from(roger_protocol::SettingsCommand::SetupStatus {
                refresh: true,
            }),
            &roger_state::ApiError::local("Backend unreachable"),
        );
        let failed_frame = render(&state);
        let errors = inline_errors(&failed_frame.ui_tree, None);
        assert!(
            errors
                .iter()
                .any(|alert| alert.message.contains("Couldn't check this Mac. Backend unreachable")),
            "expected setup load error banner to be reported as an inline error, got {errors:?}"
        );
    }

    #[test]
    fn inline_errors_skip_non_error_alerts_and_button_labels() {
        let mut tree = UiTree::default();
        let alert = |tree: &mut UiTree, test_id: Option<&str>, label: &str| {
            let idx = tree.nodes.len();
            let id = roger_core::NodeId(idx as u64);
            tree.nodes.push(roger_core::SemanticNode {
                id,
                test_id: test_id.map(str::to_string),
                role: Role::Alert,
                label: label.into(),
                value: None,
                bounds: Rect::default(),
                focused: false,
                selected: false,
                disabled: false,
                checked: None,
                children: Vec::new(),
            });
            idx
        };
        alert(&mut tree, None, "Note: Why this wasn't reproduced live");
        alert(
            &mut tree,
            Some("project-remove-question"),
            "Removes “roger” from Roger. Files on disk are not touched.",
        );
        alert(&mut tree, Some("mcp-confirm-1"), "Delete server?");
        alert(&mut tree, None, "Unmerged side-chat edits");
        let err_idx = alert(&mut tree, Some("chat-error"), "Agent exited");
        let btn_id = roger_core::NodeId(tree.nodes.len() as u64);
        tree.nodes.push(roger_core::SemanticNode {
            id: btn_id,
            test_id: Some("chat-error-retry".into()),
            role: Role::Button,
            label: "Try again".into(),
            value: None,
            bounds: Rect::default(),
            focused: false,
            selected: false,
            disabled: false,
            checked: None,
            children: Vec::new(),
        });
        tree.nodes[err_idx].children.push(btn_id);

        assert_eq!(
            inline_errors(&tree, None),
            vec![InlineAlert {
                message: "Agent exited".to_string(),
                task_id: None,
            }]
        );
    }

    #[test]
    fn settings_form_validation_is_not_reported_but_a_refused_pairing_is() {
        use roger_core::{SettingsAction, SettingsSection, UiAction};

        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let render = |state: &roger_state::AppState| {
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
        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;

        for (section, action, id, message) in [
            (
                SettingsSection::Workers,
                SettingsAction::PairWorker,
                "form-invalid-worker-pair",
                "Name, Tailscale URL, and pairing token are required.",
            ),
            (
                SettingsSection::Agents,
                SettingsAction::SubmitAgent,
                "form-invalid-agent",
                "ID, Name, and Command are required.",
            ),
            (
                SettingsSection::McpServers,
                SettingsAction::SubmitMcp,
                "form-invalid-mcp",
                "Server ID is required.",
            ),
            (
                SettingsSection::McpServers,
                SettingsAction::SetUpWithCard,
                "form-invalid-mcp-card",
                "Enter the name of the service first.",
            ),
        ] {
            state.apply_action(UiAction::OpenSettings(section));
            state.apply_action(action.into());
            let frame = render(&state);
            let shown = frame.ui_tree.find_by_test_id(id).expect(id);
            assert_eq!(shown.role, Role::Alert);
            assert_eq!(shown.label, message);
            assert_eq!(inline_errors(&frame.ui_tree, None), Vec::<InlineAlert>::new());
        }

        state.apply_action(UiAction::OpenSettings(SettingsSection::Workers));
        state.apply_failure(
            &roger_protocol::ApiCommand::from(roger_protocol::WorkerCommand::Pair {
                body: roger_protocol::WorkerPairReq::default(),
            }),
            &roger_state::ApiError::local("Worker refused the pairing"),
        );
        assert_eq!(
            inline_errors(&render(&state).ui_tree, None),
            vec![InlineAlert {
                message: "Worker refused the pairing".to_string(),
                task_id: None,
            }]
        );
    }

    #[test]
    fn setup_failure_alerts_are_not_reported_for_autofix() {
        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let render = |state: &roger_state::AppState| {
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
        let drain_reports =
            |state: &mut roger_state::AppState| -> Vec<roger_protocol::ErrorReport> {
                state.now_ms += 2_000;
                state.send_error_reports(Vec::new);
                state
                    .take_effects()
                    .into_iter()
                    .filter_map(|effect| match effect {
                        roger_state::BackendEffect::Api(cmd) => match *cmd {
                            roger_protocol::ApiCommand::Settings(
                                roger_protocol::SettingsCommand::ReportError { report },
                            ) => Some(report),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect()
            };

        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.dev_backend_status.enabled = true;
        state.now_ms = 1_000_000;
        state.projects = vec![roger_protocol::Project {
            id: "p1".into(),
            name: "Orchard".into(),
            ticket_prefix: "ORC".into(),
            ..Default::default()
        }];
        state.tasks = vec![roger_protocol::OrchTask {
            id: "otask_1".into(),
            ticket_number: 1,
            title: "Sync worker repos".into(),
            status: roger_protocol::OrchTaskStatus::Failed,
            project_id: Some("p1".into()),
            error: Some("Claude Code is signed out. Open setup to fix it.".into()),
            ..Default::default()
        }];
        state.apply_action(roger_core::UiAction::SetCanvasMode(CanvasMode::Cards));

        let card_frame = render(&state);
        let card_banner = card_frame.ui_tree.find_by_test_id("failed-card-error").unwrap();
        assert_eq!(card_banner.role, Role::Alert);
        assert!(card_frame.ui_tree.find_by_test_id("failed-open-setup").is_some());
        let card_alerts = inline_errors(&card_frame.ui_tree, state.inspector_task_id.as_deref());
        assert_eq!(
            card_alerts,
            vec![InlineAlert {
                message: "Thread failed Claude Code is signed out. Open setup to fix it."
                    .to_string(),
                task_id: Some("otask_1".to_string()),
            }]
        );
        state.report_alerts(card_alerts);
        assert!(drain_reports(&mut state).is_empty());

        state.tasks[0].error =
            Some("Claude Code needs Node.js to run. Open setup to fix it.".into());
        let install_frame = render(&state);
        assert!(install_frame.ui_tree.find_by_test_id("failed-install").is_some());
        let install_alerts = inline_errors(&install_frame.ui_tree, None);
        assert_eq!(install_alerts.len(), 1);
        state.report_alerts(install_alerts);
        assert!(drain_reports(&mut state).is_empty());

        state.tasks[0].error = Some("Card worker crashed".into());
        let card_crash_frame = render(&state);
        assert!(state.inspector_task_id.is_none());
        state.report_alerts(inline_errors(
            &card_crash_frame.ui_tree,
            state.inspector_task_id.as_deref(),
        ));
        let card_reported = drain_reports(&mut state);
        assert_eq!(card_reported.len(), 1);
        assert_eq!(card_reported[0].message, "Thread failed Card worker crashed");
        assert_eq!(card_reported[0].task_id.as_deref(), Some("otask_1"));

        state.tasks[0].error = Some("Claude Code is signed out. Open setup to fix it.".into());
        state.apply_action(roger_core::UiAction::OpenInspector {
            task_id: "otask_1".into(),
            tab: roger_core::InspectorTab::Diff,
        });
        let inspector_frame = render(&state);
        let inspector_banner = inspector_frame
            .ui_tree
            .find_by_test_id("inspector-failure")
            .unwrap();
        assert_eq!(inspector_banner.role, Role::Alert);
        state.report_alerts(inline_errors(
            &inspector_frame.ui_tree,
            state.inspector_task_id.as_deref(),
        ));
        assert!(drain_reports(&mut state).is_empty());

        state.tasks[0].error = Some("Worker crashed unexpectedly".into());
        let crash_frame = render(&state);
        state.report_alerts(inline_errors(
            &crash_frame.ui_tree,
            state.inspector_task_id.as_deref(),
        ));
        let reported = drain_reports(&mut state);
        assert_eq!(reported.len(), 1);
        assert_eq!(reported[0].message, "Thread failed Worker crashed unexpectedly");
        assert_eq!(reported[0].task_id.as_deref(), Some("otask_1"));
    }

    #[test]
    fn autofix_links_render_on_failed_card_inspector_and_review_card() {
        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let render = |state: &roger_state::AppState| {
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

        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.now_ms = 1_000_000;
        state.projects = vec![roger_protocol::Project {
            id: "p1".into(),
            name: "Roger".into(),
            ticket_prefix: "ROGR".into(),
            ..Default::default()
        }];
        state.tasks = vec![
            roger_protocol::OrchTask {
                id: "otask_broken".into(),
                ticket_number: 10,
                title: "Broken worker thread".into(),
                status: roger_protocol::OrchTaskStatus::Failed,
                project_id: Some("p1".into()),
                error: Some("Fetch crashed".into()),
                autofix_link: Some(roger_protocol::OrchAutofixLink {
                    task_id: "otask_fix".into(),
                    state: roger_protocol::AutofixLinkState::Active,
                }),
                ..Default::default()
            },
            roger_protocol::OrchTask {
                id: "otask_fix".into(),
                ticket_number: 11,
                title: "Fix: Thread failed Fetch crashed".into(),
                status: roger_protocol::OrchTaskStatus::ReadyToShip,
                project_id: Some("p1".into()),
                work_key: Some("autofix/abcdef1234567890".into()),
                source_task_ids: vec!["otask_broken".into()],
                branch: Some("roger/fix-fetch".into()),
                ..Default::default()
            },
        ];
        state.apply_action(roger_core::UiAction::SetCanvasMode(CanvasMode::Cards));

        let review_frame = render(&state);
        assert!(review_frame
            .ui_tree
            .find_by_test_id("card-source-chip-otask_broken")
            .is_some());

        state.apply_action(roger_core::UiAction::OpenInspector {
            task_id: "otask_broken".into(),
            tab: roger_core::InspectorTab::Diff,
        });
        let inspector_frame = render(&state);
        let link = inspector_frame
            .ui_tree
            .find_by_test_id("inspector-autofix-link")
            .expect("inspector autofix link row");
        assert_ne!(link.role, Role::Alert);

        state.tasks.retain(|t| t.id != "otask_fix");
        state.apply_action(roger_core::UiAction::CloseInspector);
        let failed_frame = render(&state);
        let card_link = failed_frame
            .ui_tree
            .find_by_test_id("failed-card-autofix-link")
            .expect("failed card autofix link row");
        assert_ne!(card_link.role, Role::Alert);
    }

    #[test]
    fn worker_update_alerts_are_not_reported_for_autofix() {
        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();
        let render = |state: &roger_state::AppState| {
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
        let drain_reports =
            |state: &mut roger_state::AppState| -> Vec<roger_protocol::ErrorReport> {
                state.now_ms += 2_000;
                state.send_error_reports(Vec::new);
                state
                    .take_effects()
                    .into_iter()
                    .filter_map(|effect| match effect {
                        roger_state::BackendEffect::Api(cmd) => match *cmd {
                            roger_protocol::ApiCommand::Settings(
                                roger_protocol::SettingsCommand::ReportError { report },
                            ) => Some(report),
                            _ => None,
                        },
                        _ => None,
                    })
                    .collect()
            };

        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.this_machine.hub = true;
        state.this_machine.role = roger_protocol::MachineRole::Hub;
        state.dev_backend_status.enabled = true;
        state.now_ms = 1_000_000;
        state.workers = vec![
            roger_protocol::WorkerNodeView {
                id: "mini".into(),
                name: "Mac Mini".into(),
                status: roger_protocol::WorkerNodeStatus::Online,
                last_error: Some("Worker unreachable (connection timed out)".into()),
                mismatch: Some(roger_protocol::WorkerMismatchKind::BuildMismatch),
                update_available: true,
                update_status: roger_protocol::WorkerUpdateStatus {
                    state: roger_protocol::WorkerUpdateState::Failed,
                    error: Some("Could not send the update to Mac Mini: connection refused".into()),
                    attempts: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
            roger_protocol::WorkerNodeView {
                id: "omarchy".into(),
                name: "omarchy".into(),
                status: roger_protocol::WorkerNodeStatus::Online,
                mismatch: Some(roger_protocol::WorkerMismatchKind::PlatformMismatch),
                update_available: true,
                telemetry: roger_protocol::WorkerTelemetry {
                    load: Some(roger_protocol::WorkerLoad {
                        stage: roger_protocol::LoadStage::Pausing,
                        reason: Some("RAM above 90% cap".into()),
                        since: None,
                        caps: roger_protocol::LoadCaps::default(),
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
        ];
        state.project_origin_statuses.insert(
            "proj_1".into(),
            roger_protocol::ProjectOriginStatus {
                project_id: "proj_1".into(),
                origin_url: None,
                hub: roger_protocol::BaseSyncOutcome::UpToDate,
                workers: vec![(
                    "mini".into(),
                    roger_protocol::OriginSync::AuthFailed {
                        error: "Permission denied (publickey)".into(),
                    },
                )],
            },
        );

        let main_frame = render(&state);
        let main_banner = main_frame
            .ui_tree
            .find_by_test_id("version-mismatch-banner")
            .expect("version mismatch banner");
        assert_eq!(main_banner.role, Role::Alert);
        assert_eq!(
            main_banner.label,
            "2 workers need updates (1 failed): Affected: Mac Mini, omarchy. Open Workers to inspect or retry."
        );
        let main_alerts = inline_errors(&main_frame.ui_tree, None);
        assert!(
            main_alerts.is_empty(),
            "expected worker mismatch banner not to be reported, got {main_alerts:?}"
        );
        state.report_alerts(main_alerts);
        assert!(drain_reports(&mut state).is_empty());

        state.apply_action(roger_core::UiAction::OpenSettings(
            roger_core::SettingsSection::Workers,
        ));
        state
            .features
            .settings
            .draft
            .expanded_workers
            .extend(["mini".into(), "omarchy".into()]);
        let workers_frame = render(&state);
        let worker_err = workers_frame
            .ui_tree
            .find_by_test_id("worker-update-error-mini")
            .expect("worker update error banner");
        assert_eq!(worker_err.role, Role::Alert);
        let last_err = workers_frame
            .ui_tree
            .find_by_test_id("worker-last-error-mini")
            .expect("worker last error banner");
        assert_eq!(last_err.role, Role::Alert);
        let origin_err = workers_frame
            .ui_tree
            .find_by_test_id("worker-origin-error-mini")
            .expect("worker origin error banner");
        assert_eq!(origin_err.role, Role::Alert);
        let load_err = workers_frame
            .ui_tree
            .find_by_test_id("worker-load-reason-omarchy")
            .expect("worker load pausing banner");
        assert_eq!(load_err.role, Role::Alert);
        let settings_alerts = inline_errors(&workers_frame.ui_tree, None);
        assert!(
            settings_alerts.is_empty(),
            "expected worker status error banners not to be reported, got {settings_alerts:?}"
        );
        state.report_alerts(settings_alerts);
        assert!(drain_reports(&mut state).is_empty());

        state.connection = roger_state::ConnectionStatus::Offline("Backend unreachable".into());
        let offline_frame = render(&state);
        let offline_alerts = inline_errors(&offline_frame.ui_tree, None);
        assert!(
            offline_alerts
                .iter()
                .any(|alert| alert.message.contains("Backend unreachable")),
            "expected connection error banner to remain reportable, got {offline_alerts:?}"
        );
    }

    #[test]
    fn hub_away_prompt_is_not_reported_as_inline_error() {
        let tokens = roger_tokens::TokenStore::embedded()
            .resolve(roger_core::ThemeMode::Dark, roger_core::AccentName::Indigo);
        let fonts = roger_text::FontEngine::new();
        let ui = roger_kit::Interaction::default();

        let mut state = roger_state::AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.connection = roger_state::ConnectionStatus::Connected;
        state.dev_backend_status.enabled = true;
        state.now_ms = 1_000_000;
        state.chat = Some(roger_protocol::Chat {
            id: "chat-1".into(),
            is_orchestrator: true,
            ..Default::default()
        });
        state.this_machine = roger_protocol::HubInfo {
            hub: false,
            name: "MacBook Pro".into(),
            role: roger_protocol::MachineRole::Member,
            ..Default::default()
        };
        state.features.settings.hub.connected = true;
        state.features.settings.hub.hub_name = Some("Raspberry Pi 5".into());
        state.apply_server_event(roger_protocol::ServerEvent::HubWorkersUpdated(
            roger_protocol::HubWorkersResponse {
                hub_name: "Raspberry Pi 5".into(),
                reachable: false,
                as_of: None,
                workers: Vec::new(),
                held: Vec::new(),
            },
        ));
        state.composer_text = "Check the deploy status".into();
        assert!(state.apply_action(roger_core::UiAction::SubmitComposer).is_none());

        let frame = roger_views::render_view_with(
            &state,
            &tokens,
            Size::new(1280.0, 820.0),
            ViewMode::Main,
            0.0,
            &ui,
            1,
            &fonts,
        );
        let notice = frame
            .ui_tree
            .find_by_test_id("launcher-hub-away")
            .expect("launcher hub-away notice");
        assert_eq!(notice.role, Role::Alert);
        assert!(notice.label.contains("Raspberry Pi 5 is away"));
        let alerts = inline_errors(&frame.ui_tree, None);
        assert!(
            alerts.is_empty(),
            "expected launcher-hub-away prompt not to be reported as an error, got {alerts:?}"
        );
    }
}
