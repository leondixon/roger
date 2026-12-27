use super::*;

impl NativeApp {
    pub(super) fn perform_action(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: SessionId,
        action: NativeAction,
    ) -> Result<()> {
        match action {
            NativeAction::OpenExternal(url) => open_external(&url),
            NativeAction::OpenPath(path) => open_path(Path::new(&path)),
            NativeAction::RevealInFinder(path) => reveal_in_finder(Path::new(&path)),
            NativeAction::CopyText(text) => self.session(id)?.input.copy_text(&text),
            NativeAction::CopyImage { url } => {
                let (file, token) = self.backend_file(id, &url)?;
                self.fetch(id, file, token, move |bytes| NativeAppEvent::ImageFetched {
                    session: id,
                    bytes,
                });
                Ok(())
            }
            NativeAction::SaveAttachment { url, filename } => {
                let (file, token) = self.backend_file(id, &url)?;
                let filename = file.save_name(filename.as_deref());
                self.fetch(id, file, token, move |bytes| NativeAppEvent::FileFetched {
                    session: id,
                    filename,
                    bytes,
                });
                Ok(())
            }
            NativeAction::PickFiles => {
                let proxy = self.proxy.clone();
                pick_files(self.window_of(id)?, move |paths| {
                    for event in picked_events(&paths) {
                        send(&proxy, NativeAppEvent::Session(id, event));
                    }
                })
            }
            NativeAction::PickDirectory => {
                let proxy = self.proxy.clone();
                pick_directory(self.window_of(id)?, move |path| {
                    if let Some(path) = path {
                        let event =
                            NativeEvent::DirectoryPicked(path.to_string_lossy().into_owned());
                        send(&proxy, NativeAppEvent::Session(id, event));
                    }
                })
            }
            NativeAction::SetQuickEntry { enabled, shortcut } => {
                let quick_shortcut = self
                    .quick_shortcut
                    .as_mut()
                    .context("the demo has no quick-entry shortcut")?;
                quick_shortcut.update(enabled, shortcut.as_deref())?;
                let status = quick_shortcut.status();
                self.tell_all(&NativeEvent::QuickEntry(status));
                Ok(())
            }
            NativeAction::CheckForUpdate => {
                updates::check(&self.runtime, &self.updater, |_| {});
                Ok(())
            }
            NativeAction::DownloadUpdate => {
                updates::download(&self.runtime, &self.updater);
                Ok(())
            }
            NativeAction::InstallUpdate => {
                self.updater.install()?;
                event_loop.exit();
                Ok(())
            }
            NativeAction::WatchPerf(is_on) => {
                self.perf_watcher = is_on.then(|| (id, Instant::now()));
                Ok(())
            }
            NativeAction::EnterPage { surface_id } => {
                self.session(id)?.enter_page(surface_id);
                Ok(())
            }
            NativeAction::PostWebMessage { surface_id, json } => self
                .session(id)?
                .web
                .as_ref()
                .context("this window shows no web pages")?
                .post_message(&surface_id, &json),
            NativeAction::CaptureScreenshot => self.capture_screenshot(id),
            NativeAction::ToggleScreenRecording => self.toggle_screen_recording(id),
        }
    }

    pub(super) fn window_of(&self, id: SessionId) -> Result<&Window> {
        self.sessions
            .get(&id)
            .and_then(RogerAppHandler::window)
            .context("that window is already closed")
    }

    pub(super) fn backend_file(
        &mut self,
        id: SessionId,
        url: &str,
    ) -> Result<(BackendFile, Option<String>)> {
        let client = self
            .session(id)?
            .live_client
            .as_ref()
            .context("the demo has no backend to fetch files from")?;
        let file = BackendFile::resolve(url, &client.base_url().parse()?)?;
        Ok((file, client.auth_token().map(String::from)))
    }

    pub(super) fn fetch(
        &self,
        id: SessionId,
        file: BackendFile,
        token: Option<String>,
        on_fetched: impl FnOnce(Vec<u8>) -> NativeAppEvent + Send + 'static,
    ) {
        let proxy = self.proxy.clone();
        self.runtime.spawn(async move {
            let event = match file.fetch(token.as_deref()).await {
                Ok(bytes) => on_fetched(bytes),
                Err(error) => {
                    NativeAppEvent::Session(id, NativeEvent::Failed(format!("{error:#}")))
                }
            };
            send(&proxy, event);
        });
    }

    pub(super) fn save_fetched(
        &self,
        id: SessionId,
        filename: String,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let suggestion = SaveSuggestion {
            directory: std::env::home_dir().map(|home| home.join("Downloads")),
            filename,
        };
        let proxy = self.proxy.clone();
        pick_save_path(self.window_of(id)?, &suggestion, move |path| {
            let Some(path) = path else {
                return;
            };
            let event = match std::fs::write(&path, &bytes) {
                Ok(()) => NativeEvent::Saved {
                    path: path.display().to_string(),
                },
                Err(error) => {
                    NativeEvent::Failed(format!("failed to save {}: {error}", path.display()))
                }
            };
            send(&proxy, NativeAppEvent::Session(id, event));
        })
    }
}
