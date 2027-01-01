use crate::{AppState, BackendEffect};

impl AppState {
    pub fn backend_stopped(&self) -> Option<&str> {
        self.features.shell.backend_stopped.as_deref()
    }

    pub fn set_backend_stopped(&mut self, reason: Option<String>) {
        self.features.shell.backend_stopped = reason;
        self.bump_rev();
    }

    pub(crate) fn restart_backend(&mut self) -> Option<BackendEffect> {
        self.features.shell.backend_stopped.take()?;
        self.bump_rev();
        Some(BackendEffect::RestartBackend)
    }
}
