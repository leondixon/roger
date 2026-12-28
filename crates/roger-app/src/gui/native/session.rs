use super::*;
use roger_state::clock::now_ms;
use roger_state::features::shell::{QuickMessage, RestartState};
use roger_state::fields::files_target;

impl RogerAppHandler {
    pub(in crate::gui) fn sync_web_surfaces(&mut self) {
        let surfaces = &self.last_frame.web_surfaces;
        if self.web.is_none() {
            let Some(ws) = self.window_state.as_ref().filter(|_| !surfaces.is_empty()) else {
                return;
            };
            match open_web_host(&ws.window, self.live_client.as_ref(), self.id, &self.proxy) {
                Ok(host) => self.web = Some(host),
                Err(error) => {
                    tracing::error!("web surfaces are unavailable: {error:#}");
                    return;
                }
            }
        }
        if let Some(web) = &mut self.web {
            web.sync(surfaces, self.last_viewport, self.zoom);
        }
        self.sync_page_focus();
    }

    pub(super) fn enter_page(&mut self, surface_id: String) {
        self.page_to_enter = Some(surface_id);
        self.sync_page_focus();
    }

    pub(in crate::gui) fn sync_page_focus(&mut self) {
        let Some(web) = &self.web else {
            return;
        };
        let focused = self.input.ui.focused_page(&self.last_frame);
        if self.page_to_enter.as_deref() != focused {
            self.page_to_enter = None;
        }
        // why: a page that is still loading or scrolled away gets the keyboard once it shows.
        if self.page_to_enter.as_deref().is_some_and(|id| web.enter(id)) {
            self.page_to_enter = None;
        }
        if self.page_with_keyboard.is_some() && self.page_with_keyboard.as_deref() != focused {
            web.leave();
        }
    }

    pub(super) fn page_focus_changed(&mut self, event: WebEvent) {
        let WebEvent { surface_id, kind } = event;
        let input = match kind {
            WebEventKind::Left(exit) => {
                self.page_with_keyboard = None;
                InputEvent::PageLeft { surface_id, exit }
            }
            _ => {
                // why: the keyboard may have moved on since the page reported this.
                if self.web.as_ref().and_then(WebHost::entered) != Some(surface_id.as_str()) {
                    return;
                }
                self.page_with_keyboard = Some(surface_id.clone());
                InputEvent::PageEntered { surface_id }
            }
        };
        self.send_input(input);
    }

    pub(super) fn window(&self) -> Option<&Window> {
        self.window_state.as_ref().map(|ws| ws.window.as_ref())
    }

    pub(super) fn has_focus(&self) -> bool {
        self.window().is_some_and(Window::has_focus)
    }

    pub(super) fn tell(&mut self, event: NativeEvent) {
        self.state.apply_native_event(event);
        self.mark_dirty(LayoutCause::Native);
    }

    pub(super) fn apply_hub_event(&mut self, event: roger_state::HubEvent) {
        self.state.apply_hub_event(event);
        self.run_waiting_effects();
        self.mark_dirty(LayoutCause::Native);
    }

    pub(super) fn act(&mut self, action: UiAction) {
        self.dispatch_action(action);
        self.mark_dirty(LayoutCause::Native);
    }

    pub(super) fn focus_field(&mut self, id: &str) {
        self.layout_now(self.view_time());
        if self.last_frame.interaction.stop(id).is_none() {
            return;
        }
        let id = id.to_string();
        self.input
            .ui
            .command(UiCommand::Focus { id }, &self.last_frame);
        for action in self.input.ui.take_actions() {
            self.dispatch_action(action);
        }
        self.mark_dirty(LayoutCause::Native);
        self.sync_page_focus();
    }

    pub(super) fn set_zoom(&mut self, zoom: f32) {
        let zoom = zoom.clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
        // why: the pointer has not moved on screen, but it is over another part of the layout now.
        let shift = self.zoom / zoom;
        self.input.rescale_pointer(shift);
        if self.input.ui.pointer().is_some() {
            self.send_input(InputEvent::PointerMove(self.input.pointer()));
        }
        self.zoom = zoom;
        self.mark_dirty(LayoutCause::Native);
    }

    pub(super) fn edit(&mut self, command: EditCommand) {
        if self.layout_due.is_due() {
            self.layout_now(self.view_time());
        }
        if let Some(actions) = self.input.terminal_edit(&self.state, command) {
            self.report_clipboard_problem();
            for action in actions {
                self.act(action);
            }
            return;
        }
        let response = self.input.edit(command, &self.last_frame, &self.fonts);
        self.report_clipboard_problem();
        for action in response.actions {
            self.dispatch_action(action);
        }
        if !response.handled {
            match command {
                EditCommand::Paste => self.paste_into_plain_field(false),
                EditCommand::PasteText => self.paste_into_plain_field(true),
                _ => {}
            }
        }
        self.mark_dirty(LayoutCause::Native);
    }

    pub(super) fn correction_at(&self, at: Point) -> Option<Correction> {
        let ui = &self.input.ui;
        let (id, word) = ui.misspelling_at(&self.last_frame, &self.fonts, at)?;
        let text = self.last_frame.interaction.editor(&id)?.display_text.clone();
        let guesses = spelling::guesses(&text, word.clone());
        Some(Correction {
            id,
            text,
            word,
            guesses,
        })
    }

    pub(super) fn correct(&mut self, index: usize) {
        let Some(mut correction) = self.correction.take() else {
            return;
        };
        let editor = self.last_frame.interaction.editor(&correction.id);
        let unchanged = editor.is_some_and(|e| e.display_text == correction.text);
        if !unchanged || index >= correction.guesses.len() {
            return;
        }
        let command = UiCommand::InsertText {
            id: correction.id,
            text: correction.guesses.swap_remove(index),
            range: Some((correction.word.start, correction.word.end)),
        };
        self.input.ui.command(command, &self.last_frame);
        for action in self.input.ui.take_actions() {
            self.dispatch_action(action);
        }
        self.mark_dirty(LayoutCause::Native);
    }

    pub(super) fn ignore_spelling(&mut self) -> bool {
        let Some(correction) = self.correction.take() else {
            return false;
        };
        let Some(word) = correction.text.get(correction.word) else {
            return false;
        };
        spelling::ignore(word);
        self.input.ui.forget_spelling();
        self.mark_dirty(LayoutCause::Native);
        true
    }

    pub(super) fn learn_spelling(&mut self) -> bool {
        let Some(correction) = self.correction.take() else {
            return false;
        };
        let Some(word) = correction.text.get(correction.word) else {
            return false;
        };
        spelling::learn(word);
        self.input.ui.forget_spelling();
        self.mark_dirty(LayoutCause::Native);
        true
    }

    /// why: a field that is not a toolkit editor yet only grows at the end.
    pub(in crate::gui) fn paste_into_plain_field(&mut self, is_plain: bool) {
        if let Some(draft) = self.plain_field_draft().filter(|_| !is_plain) {
            let paths = self.input.clipboard_files();
            self.report_clipboard_problem();
            if !paths.is_empty() {
                self.act(UiAction::DropFiles {
                    target: files_target(&draft),
                    paths,
                });
                return;
            }
        }
        if let Some(text) = self.input.clipboard_text().filter(|text| !text.is_empty()) {
            self.act(UiAction::TypeText(text));
        }
    }

    pub(in crate::gui) fn send_files(&mut self, event: InputEvent) {
        let handled = self.send_input(event.clone());
        if let InputEvent::FilesDrop { paths, .. } = event {
            if let Some(draft) = self.plain_field_draft().filter(|_| !handled) {
                self.act(UiAction::DropFiles {
                    target: files_target(&draft),
                    paths,
                });
            }
        }
    }

    fn plain_field_draft(&self) -> Option<String> {
        self.state
            .typed_draft()
            .filter(|_| !self.state.settings_open && !self.state.setup_open)
    }

    pub(in crate::gui) fn report_clipboard_problem(&mut self) {
        if let Some(problem) = self.input.take_clipboard_problem() {
            tracing::warn!("{problem:#}");
            self.tell(NativeEvent::Failed(format!("{problem:#}")));
        }
    }

    pub(super) fn edit_state(&self) -> Option<EditState> {
        let focused = self.input.ui.focus.focused_test_id.as_deref();
        self.state
            .terminal_edit_state(focused)
            .or_else(|| self.input.ui.edit_state(&self.last_frame))
    }

    /// why: a message sent while the app still loads would be lost.
    pub(super) fn is_ready_for_messages(&self) -> bool {
        self.live_client.is_none() || self.state.chat.is_some()
    }

    /// why: restoring before the initial bootstrap arrives would drop the user into an empty screen.
    pub(super) fn is_ready_for_restore(&self) -> bool {
        self.live_client.is_none() || self.state.is_loaded()
    }

    pub(super) fn restore_screen(&mut self, restart: &RestartState) {
        self.state.tick(now_ms());
        self.state.restore_screen(restart);
        self.run_waiting_effects();
        self.mark_dirty(LayoutCause::Native);
    }

    pub(super) fn send_quick_entry(&mut self, message: QuickMessage) {
        self.state.tick(now_ms());
        if let Some(effect) = self.state.send_quick_entry(message) {
            self.perform(effect);
        }
        self.run_waiting_effects();
        self.mark_dirty(LayoutCause::Native);
    }
}

pub(super) fn picked_events(paths: &[PathBuf]) -> Vec<NativeEvent> {
    let mut files = Vec::new();
    let mut events = Vec::new();
    for path in paths {
        match describe_picked_file(path) {
            Ok(file) => files.push(file),
            Err(error) => events.push(NativeEvent::Failed(format!("{error:#}"))),
        }
    }
    if !files.is_empty() {
        events.insert(0, NativeEvent::FilesPicked(files));
    }
    events
}

fn open_web_host(
    window: &Window,
    client: Option<&BackendClient>,
    id: SessionId,
    proxy: &EventLoopProxy<AppUserEvent>,
) -> Result<WebHost> {
    let backend = client
        .map(|client| WebBackend::new(client.base_url(), client.auth_token().map(String::from)))
        .transpose()?;
    let proxy = proxy.clone();
    WebHost::new(window, backend, move |event| {
        send(&proxy, NativeAppEvent::Session(id, NativeEvent::Web(event)));
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_that_cannot_be_attached_are_reported_beside_the_others() {
        let events = picked_events(&[PathBuf::from("/nonexistent"), PathBuf::from("Cargo.toml")]);
        assert!(matches!(&events[0], NativeEvent::FilesPicked(files) if files.len() == 1));
        assert!(matches!(&events[1], NativeEvent::Failed(_)));
        assert!(picked_events(&[]).is_empty());
    }
}
