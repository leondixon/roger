use super::effects::{apply_link_event, Arrival, BackendLink, EventReplay};
use super::native::{self, NativeRequest};
use super::window::release_malloc_pressure;
use super::{LayoutCause, RogerAppHandler, HOT_CHECK_INTERVAL};
use crate::backend::BackendHandle;
use roger_core::{InputEvent, Size, UiAction, ViewMode};
use roger_state::clock::now_ms;
use roger_state::features::shell::KeyContext;
use roger_state::logic::integrations::shortcuts::KeyPress;
use roger_state::{BackendEffect, LinkEvent};
use std::time::Instant;
use winit::event::KeyEvent;
use winit::keyboard::PhysicalKey;

impl RogerAppHandler {
    pub(super) fn drain_live_events(&mut self) -> bool {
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
        let ticked = self.state.tick(now_ms());
        let mut dirty = false;
        let backend = self.backend.as_deref();
        self.state
            .send_error_reports(|| backend.map(BackendHandle::log_lines).unwrap_or_default());
        while let Some(arrival) = self.next_arrival() {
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
            let streams_text = arrival.streams_text();
            if let Some(notification) = event.and_then(|event| self.state.notification_for(event)) {
                self.native_requests
                    .push(NativeRequest::Notify(notification));
            }
            match (&mut self.link, arrival) {
                (Some(link), arrival) => link.apply(arrival, &mut self.state),
                (None, Arrival::Link(event)) => apply_link_event(*event, &mut self.state),
                (None, Arrival::Answer(_)) => unreachable!("only a backend link gives answers"),
            }
            if streams_text {
                self.stream_dirty = true;
            } else if let Some(task_id) = coalesce_task_id {
                if self.task_visible_on_screen(&task_id) {
                    self.stream_dirty = true;
                }
            } else {
                dirty = true;
            }
        }
        self.layout_due.mark_if(ticked, LayoutCause::Clock);
        self.layout_due.mark_if(dirty, LayoutCause::Event);
        let had_effects = self.run_waiting_effects();
        self.layout_due.mark_if(had_effects, LayoutCause::Effect);
        dirty |= ticked | had_effects;
        if dirty {
            self.stream_dirty = false;
            self.sync_window_theme();
            self.redraw_needed = true;
        }
        dirty
    }

    fn next_arrival(&mut self) -> Option<Arrival> {
        self.link.as_mut().and_then(BackendLink::try_next).or_else(|| {
            self.replay
                .as_mut()
                .and_then(|replay| EventReplay::next_due(replay, Instant::now()))
        })
    }

    pub(super) fn run_waiting_effects(&mut self) -> bool {
        let effects = self.state.take_effects();
        let has_effects = !effects.is_empty();
        for effect in effects {
            self.perform(effect);
        }
        has_effects
    }

    pub(super) fn check_hot_reload(&mut self) -> bool {
        let interval_elapsed = self.last_hot_check.elapsed() >= HOT_CHECK_INTERVAL;
        if !interval_elapsed && !self.views.has_pending_reload() {
            return false;
        }
        let mut changed = false;
        if interval_elapsed {
            self.last_hot_check = Instant::now();
            match self.tokens.reload_if_changed() {
                Ok(true) => {
                    self.state.set_success_toast(format!(
                        "Hot-reloaded tokens (v{})",
                        self.tokens.generation()
                    ));
                    changed = true;
                }
                Ok(false) => {}
                Err(err) => {
                    self.state.set_error_toast_no_autofix(err.to_string());
                    changed = true;
                }
            }
        }
        match self.views.poll_reload_async() {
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
            self.layout_due.mark(LayoutCause::Reload);
            self.redraw_needed = true;
        }
        changed
    }

    pub(super) fn dispatch_action(&mut self, action: UiAction) {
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
        self.layout_due.mark(LayoutCause::Action);
        self.redraw_needed = true;
    }

    pub(super) fn perform(&mut self, effect: BackendEffect) {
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
            BackendEffect::SetDevAutoSync(enabled) => {
                if let Some(backend) = self.dev_backend() {
                    backend.set_auto_sync(enabled);
                }
            }
            BackendEffect::ReloadDevBackend if self.dev_backend().is_some() => {
                let target = self.state.dev_backend_status.target;
                let waiting = self.state.dev_backend_status.state
                    == roger_core::DevBackendState::WaitingSafePoint;
                self.dev_backend().inspect(|backend| {
                    if waiting {
                        backend.apply_now();
                    } else {
                        backend.reload_dev(target);
                    }
                });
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
            BackendEffect::RestartBackend => {
                self.native_requests.push(NativeRequest::RestartBackend);
            }
            BackendEffect::Hub(effect) => self.native_requests.push(NativeRequest::Hub(effect)),
            effect => match &mut self.link {
                Some(link) => link.run(effect, &mut self.state),
                None => self
                    .state
                    .set_error_toast_no_autofix("Not sent: Roger isn't connected to its backend"),
            },
        }
    }

    pub(super) fn shortcut_action(&self, press: &KeyEvent) -> Option<UiAction> {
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

    pub(super) fn has_dismissible_overlay(&self) -> bool {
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

    pub(super) fn send_input(&mut self, event: InputEvent) -> bool {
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
        if self.layout_due.is_due() && !moving && self.last_viewport.width > 0.0 {
            // why: a click or key must act on what the previous one led to, even when both
            // arrive before the next repaint.
            self.layout_now(self.view_time());
        }
        let route = self.input.terminal_route(&self.state, &event, &self.last_frame);
        if let Some(route) = route.as_ref().filter(|route| !route.toolkit) {
            for action in route.actions.clone() {
                self.dispatch_action(action);
            }
            self.mark_dirty(LayoutCause::Input);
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
        if response.repaint && !self.layout_due.is_due() && !hover_shows {
            let tokens = self.tokens.resolve(self.state.theme, self.state.accent);
            self.input
                .ui
                .repaint_selection(&mut self.last_frame, &tokens, &self.fonts);
            self.redraw_needed = true;
            if let Some(ws) = &self.window_state {
                ws.window.request_redraw();
            }
        } else if response.handled || hover_shows {
            self.mark_dirty(LayoutCause::Input);
        }
        self.sync_page_focus();
        response.handled
    }
}
