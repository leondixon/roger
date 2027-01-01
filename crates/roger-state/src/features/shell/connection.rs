use crate::{AppState, BackendEffect, ConnectionStatus};

// why: a socket that comes straight back should not flash a warning.
const RECONNECT_GRACE_MS: i64 = 1500;

#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Load {
    waiting: bool,
    done: bool,
    refreshing: bool,
    error: Option<String>,
    lost_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstLoad<'a> {
    Waiting,
    Failed(&'a str),
}

impl AppState {
    pub fn first_load(&self) -> Option<FirstLoad<'_>> {
        let load = &self.features.shell.load;
        if load.done || !self.connection.is_live() {
            return None;
        }
        let failed = load.error.as_deref().map(FirstLoad::Failed);
        failed.or(load.waiting.then_some(FirstLoad::Waiting))
    }

    pub fn is_loaded(&self) -> bool {
        !self.connection.is_live() || self.features.shell.load.done
    }

    pub fn begin_load(&mut self) {
        self.features.shell.load.waiting = true;
    }

    pub(crate) fn note_loaded(&mut self) {
        self.features.shell.load.done = true;
        self.features.shell.load.refreshing = false;
        self.features.shell.load.error = None;
    }

    pub fn is_refreshing(&self) -> bool {
        self.features.shell.load.refreshing
    }

    pub(crate) fn refresh(&mut self) -> Option<BackendEffect> {
        if !self.connection.is_live() {
            return None;
        }
        self.features.shell.load.refreshing = true;
        Some(if self.connection.is_connected() {
            BackendEffect::RefreshBootstrap
        } else {
            BackendEffect::Reconnect
        })
    }

    pub fn load_failed(&mut self, message: &str) {
        self.features.shell.load.refreshing = false;
        if self.features.shell.load.done {
            self.set_error_toast_no_autofix(format!("Couldn't reload Roger: {message}"));
        } else {
            if !self.connection.is_connected() {
                self.connection = ConnectionStatus::Offline(message.to_string());
            }
            self.features.shell.load.error = Some(message.to_string());
            self.bump_rev();
        }
    }

    pub fn resync_failed(&mut self) {
        self.discard_resync();
        self.push_toast(
            "Reconnected, but failed to sync latest updates",
            roger_core::ToastVariant::Error,
            false,
            Some(super::ToastAction {
                label: "Retry".into(),
                action: Box::new(roger_core::ShellAction::Reload.into()),
            }),
        );
    }

    pub(crate) fn retry_load(&mut self) {
        self.features.shell.load.error = None;
        self.begin_load();
    }

    pub fn set_connection(&mut self, status: ConnectionStatus) {
        let load = &mut self.features.shell.load;
        if status.is_connected() || !status.is_live() {
            load.lost_at = None;
        } else {
            load.lost_at.get_or_insert(self.now_ms);
        }
        if status.is_live() {
            self.clear_socket_streams();
        }
        if status.is_connected() {
            self.features.shell.backend_stopped = None;
            self.features.chats.forget_lost_errors();
        } else {
            self.discard_resync();
        }
        self.connection = status;
        self.bump_rev();
    }

    pub fn connection_error(&self) -> Option<&str> {
        match &self.connection {
            ConnectionStatus::Offline(message) => Some(message),
            _ => None,
        }
    }

    pub fn is_reconnecting(&self) -> bool {
        let lost_long_enough = self
            .features
            .shell
            .load
            .lost_at
            .is_some_and(|at| self.now_ms - at >= RECONNECT_GRACE_MS);
        lost_long_enough
            && self.features.shell.load.done
            && self.connection_error().is_none()
            && self.backend_stopped().is_none()
            && !self.connection.is_connected()
    }

    pub(crate) fn reconnect_notice_due_in(&self) -> Option<i64> {
        let due = self.features.shell.load.lost_at? + RECONNECT_GRACE_MS;
        (due > self.now_ms).then(|| due - self.now_ms)
    }

    pub(crate) fn reconnect_notice_appears(&self, elapsed_ms: i64) -> bool {
        self.features.shell.load.lost_at.is_some_and(|at| {
            let waited = self.now_ms - at;
            waited >= RECONNECT_GRACE_MS && waited - elapsed_ms < RECONNECT_GRACE_MS
        })
    }
}
