use super::*;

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
    }

    pub(super) fn window(&self) -> Option<&Window> {
        self.window_state.as_ref().map(|ws| ws.window.as_ref())
    }

    pub(super) fn has_focus(&self) -> bool {
        self.window().is_some_and(Window::has_focus)
    }

    pub(super) fn tell(&mut self, event: NativeEvent) {
        self.state.apply_native_event(event);
        self.mark_dirty();
    }

    pub(super) fn act(&mut self, action: UiAction) {
        self.dispatch_action(action);
        self.mark_dirty();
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
        self.mark_dirty();
    }

    pub(super) fn paste(&mut self, is_plain: bool) -> Result<()> {
        match read_paste()? {
            Paste::Files(paths) if !is_plain => self.tell_picked(&paths),
            Paste::Image(png) if !is_plain => {
                let file = store_pasted_image(&png)?;
                self.tell(NativeEvent::FilesPicked(vec![file]));
            }
            Paste::Text(text) => self.insert_text(text),
            Paste::Files(_) | Paste::Image(_) => {
                if let Some(text) = self.input.clipboard_text() {
                    self.insert_text(text);
                }
            }
            Paste::Empty => {}
        }
        Ok(())
    }

    fn insert_text(&mut self, text: String) {
        if !self.send_input(InputEvent::TextInput(text.clone())) {
            self.act(UiAction::TypeText(text));
        }
    }

    pub(super) fn tell_picked(&mut self, paths: &[PathBuf]) {
        for event in picked_events(paths) {
            self.tell(event);
        }
    }

    /// Whether a message can be sent to Roger yet, rather than lost while the app still loads.
    pub(super) fn is_ready_for_messages(&self) -> bool {
        self.live_client.is_none() || self.state.chat.is_some()
    }

    pub(super) fn submit_quick_entry(&mut self, text: String) {
        let draft = std::mem::replace(&mut self.state.composer_text, text);
        self.act(UiAction::SubmitComposer);
        // why: a refused message stays in the composer, where the user can send it again.
        if self.state.composer_text.is_empty() {
            self.state.composer_text = draft;
        }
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
