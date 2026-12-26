use super::*;

/// What the quick-entry window asks for instead of acting on its own state.
pub(in crate::gui) fn quick_entry_request(
    action: &UiAction,
    state: &AppState,
) -> Option<NativeRequest> {
    match action {
        UiAction::SubmitActiveInput | UiAction::SubmitComposer => {
            Some(NativeRequest::SubmitQuickEntry(state.composer_text.clone()))
        }
        UiAction::CloseOverlay => Some(NativeRequest::HideQuickEntry),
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
        let draft = std::mem::take(&mut session.state.composer_text);
        session.state = AppState {
            view_mode: ViewMode::QuickEntry,
            composer_text: draft,
            active_input: TextInputTarget::Launcher,
            status_toast: None,
            native: Default::default(),
            ..source
        };
        session.sync_window_theme();
        session.mark_dirty();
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
        let state = AppState {
            view_mode: ViewMode::QuickEntry,
            ..self.template.state.clone()
        };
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
        text: &str,
    ) -> Result<()> {
        if text.trim().is_empty() {
            return Ok(());
        }
        let text = validate_quick_entry_text(text)?.to_string();
        if let Some(id) = self.quick {
            self.session(id)?.state.composer_text.clear();
        }
        self.hide_quick_entry(false)?;
        self.focus_main_window(event_loop);
        self.quick_submits.push_back(text);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quick_entry_window_hands_its_text_over_and_keeps_its_own_state_out_of_it() {
        let state = AppState {
            composer_text: "fix the build".to_string(),
            ..Default::default()
        };
        assert_eq!(
            quick_entry_request(&UiAction::SubmitActiveInput, &state),
            Some(NativeRequest::SubmitQuickEntry("fix the build".into()))
        );
        assert_eq!(
            quick_entry_request(&UiAction::CloseOverlay, &state),
            Some(NativeRequest::HideQuickEntry)
        );
        assert_eq!(
            quick_entry_request(&UiAction::TypeText("a".into()), &state),
            None
        );
    }
}
