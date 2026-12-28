use super::*;
use roger_state::features::shell::QuickMessage;

const QUICK_SEND_WAIT: Duration = Duration::from_secs(30);

/// why: the quick-entry window asks for these instead of acting on its own state.
pub(in crate::gui) fn quick_entry_request(
    action: &UiAction,
    state: &AppState,
) -> Option<NativeRequest> {
    match action {
        UiAction::CloseOverlay if !state.features.shell.quick.picking => {
            Some(NativeRequest::HideQuickEntry)
        }
        _ => None,
    }
}

impl NativeApp {
    pub(super) fn toggle_quick_entry(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        if self.quick_visibility.is_visible() {
            return self.hide_quick_entry(true);
        }
        let is_roger_focused = self.sessions.values().any(RogerAppHandler::has_focus);
        let id = match self.quick {
            Some(id) => id,
            None => self.open_quick_entry_window(event_loop),
        };
        let source = self
            .main
            .and_then(|id| self.sessions.get(&id))
            .map_or(&self.template.state, |main| &main.state)
            .clone();
        let session = self.session(id)?;
        let previous = std::mem::replace(&mut session.state, source);
        session.state.view_mode = ViewMode::QuickEntry;
        session.state.keep_quick_entry(previous);
        session.state.active_input = TextInputTarget::Launcher;
        session.state.native = Default::default();
        session.state.clear_toast();
        session.sync_window_theme();
        session.mark_dirty(LayoutCause::Native);
        session.render_now();
        let window = session.window().context("the window did not open")?;
        place_quick_entry_window(window)?;
        // why: activating the app after the window has the keyboard would give it to the main
        // window, and the quick-entry window would hide at once.
        focus_macos_application();
        window.set_visible(true);
        window.focus_window();
        self.quick_visibility.show(is_roger_focused);
        Ok(())
    }

    pub(super) fn open_quick_entry_window(&mut self, event_loop: &ActiveEventLoop) -> SessionId {
        let id = self.next_session_id();
        let (tokens, views) = (self.native.open_views)();
        let mut state = self.template.state.clone();
        state.view_mode = ViewMode::QuickEntry;
        if let Some(draft) = self.restart.quick.take() {
            state.composer_text = draft.text;
            state.selected_project = draft.project;
        }
        let opts = GuiLaunchOptions {
            state,
            tokens,
            views,
            live_client: None,
            backend: None,
            read_only: self.template.read_only,
            fps_override: self.template.fps_override,
        };
        let mut session = RogerAppHandler::new(id, opts, self.proxy.clone());
        session.is_quick_entry = true;
        session.open_window(event_loop, |attributes| {
            attributes.with_visible(false).with_resizable(false)
        });
        self.sessions.insert(id, session);
        self.quick = Some(id);
        id
    }

    pub(super) fn hide_quick_entry(&mut self, restore_focus: bool) -> Result<()> {
        let hide = self.quick_visibility.hide(restore_focus, Instant::now());
        self.apply_hide(hide)
    }

    pub(super) fn apply_hide(&mut self, hide: Option<Hide>) -> Result<()> {
        let (Some(hide), Some(id)) = (hide, self.quick) else {
            return Ok(());
        };
        if let Some(window) = self.session(id)?.window() {
            window.set_visible(false);
        }
        if hide.hide_app {
            hide_macos_application();
        }
        Ok(())
    }

    pub(super) fn close_idle_quick_entry(&mut self) {
        let Some(id) = self.quick else {
            return;
        };
        let is_empty = self
            .sessions
            .get(&id)
            .is_none_or(|session| session.state.composer_text.trim().is_empty());
        if self.quick_visibility.should_close(Instant::now(), is_empty) {
            self.sessions.remove(&id);
            self.quick = None;
        }
    }

    pub(super) fn submit_quick_entry(
        &mut self,
        event_loop: &ActiveEventLoop,
        message: QuickMessage,
    ) -> Result<()> {
        if let Err(error) = validate_quick_entry_text(&message.text) {
            return self.finish_quick_send(event_loop, Err(format!("Not sent: {error:#}")));
        }
        if self.main.is_none() {
            self.open_main_window(event_loop);
        }
        let until = Instant::now() + QUICK_SEND_WAIT;
        self.quick_submits.push_back((message, until));
        Ok(())
    }

    pub(super) fn deliver_quick_entry(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let sending = self
            .quick
            .and_then(|id| self.sessions.get(&id))
            .is_some_and(|quick| quick.state.features.shell.quick.sending);
        if !sending {
            return Ok(());
        }
        let mut main = self.main.and_then(|id| self.sessions.get_mut(&id));
        if let Some(main) = main.as_mut().filter(|main| main.is_ready_for_messages()) {
            for (message, _) in self.quick_submits.drain(..) {
                main.send_quick_entry(message);
            }
        }
        let result = main
            .as_mut()
            .and_then(|main| main.state.take_quick_outcome())
            .or_else(|| {
                let closed = "Not sent: the Roger window was closed";
                let Some((_, until)) = self.quick_submits.front() else {
                    let waiting = main.is_some_and(|main| main.state.awaits_quick_send());
                    return (!waiting).then(|| Err(closed.to_string()));
                };
                let reason = if main.is_none() {
                    closed
                } else if Instant::now() > *until {
                    "Not sent: Roger hasn't loaded yet"
                } else {
                    return None;
                };
                self.quick_submits.clear();
                Some(Err(reason.to_string()))
            });
        match result {
            Some(result) => self.finish_quick_send(event_loop, result),
            None => Ok(()),
        }
    }

    fn finish_quick_send(
        &mut self,
        event_loop: &ActiveEventLoop,
        result: Result<(), String>,
    ) -> Result<()> {
        let Some(id) = self.quick else {
            return Ok(());
        };
        let visible = self.quick_visibility.is_visible();
        let error = result.clone().err();
        let quick = self.session(id)?;
        quick.state.finish_quick_send(result);
        quick.mark_dirty(LayoutCause::Native);
        match error {
            None if visible => {
                self.hide_quick_entry(false)?;
                self.focus_main_window(event_loop);
            }
            Some(error) if !visible => {
                if let Some(main) = self.main.and_then(|id| self.sessions.get_mut(&id)) {
                    main.tell(NativeEvent::Failed(format!(
                        "{error}. Your text is still in Quick Entry."
                    )));
                }
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_hides_quick_entry_unless_its_list_is_open() {
        let mut state = AppState::default();
        assert_eq!(
            quick_entry_request(&UiAction::CloseOverlay, &state),
            Some(NativeRequest::HideQuickEntry)
        );
        assert_eq!(
            quick_entry_request(&UiAction::TypeText("a".into()), &state),
            None
        );
        state.features.shell.quick.picking = true;
        assert_eq!(quick_entry_request(&UiAction::CloseOverlay, &state), None);
    }
}
