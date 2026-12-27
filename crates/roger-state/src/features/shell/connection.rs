use crate::{AppState, ConnectionStatus};

// why: a socket that comes straight back should not flash a warning.
const RECONNECT_GRACE_MS: i64 = 1500;

#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Load {
    waiting: bool,
    done: bool,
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

    pub fn begin_load(&mut self) {
        self.features.shell.load.waiting = true;
    }

    pub(crate) fn note_loaded(&mut self) {
        self.features.shell.load.done = true;
        self.features.shell.load.error = None;
    }

    pub fn load_failed(&mut self, message: &str) {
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
        if status.is_connected() {
            self.features.chats.forget_lost_errors();
        } else if status.is_live() {
            self.clear_socket_streams();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BackendEffect;
    use roger_core::ShellAction;
    use roger_protocol::StateSnapshotBundle;

    fn live() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        state.connection = ConnectionStatus::Connecting;
        state.tick(1_000_000);
        state.begin_load();
        state
    }

    #[test]
    fn a_failed_first_load_is_shown_until_one_succeeds() {
        let mut state = live();
        assert_eq!(state.first_load(), Some(FirstLoad::Waiting));
        state.load_failed("connection refused");
        assert_eq!(
            state.first_load(),
            Some(FirstLoad::Failed("connection refused"))
        );
        assert_eq!(state.connection_error(), Some("connection refused"));
        assert!(state.features.shell.toasts.is_empty());

        let effect = state.apply_action(ShellAction::Reload.into());
        assert_eq!(effect, Some(BackendEffect::Reconnect));
        assert_eq!(state.first_load(), Some(FirstLoad::Waiting));
        state.apply_bootstrap(StateSnapshotBundle::default());
        assert_eq!(state.first_load(), None);
    }

    #[test]
    fn a_failed_reload_is_a_toast() {
        let mut state = live();
        state.apply_bootstrap(StateSnapshotBundle::default());
        state.set_connection(ConnectionStatus::Connected);
        state.load_failed("timed out");
        assert_eq!(state.first_load(), None);
        assert_eq!(state.features.shell.toasts.len(), 1);
    }

    #[test]
    fn the_reconnect_notice_waits_out_short_drops() {
        let mut state = live();
        state.apply_bootstrap(StateSnapshotBundle::default());
        state.set_connection(ConnectionStatus::Connected);
        state.set_connection(ConnectionStatus::Reconnecting { attempt: 1 });
        assert!(!state.is_reconnecting());
        assert_eq!(state.next_tick_in(), Some(1500));
        assert!(!state.tick(1_001_000));
        assert!(state.tick(1_001_500));
        assert!(state.is_reconnecting());
        state.set_connection(ConnectionStatus::Connected);
        assert!(!state.is_reconnecting());
    }

    #[test]
    fn failed_reload_while_already_loaded_keeps_reconnecting_banner() {
        let mut state = live();
        state.apply_bootstrap(StateSnapshotBundle::default());
        state.set_connection(ConnectionStatus::Connected);
        state.set_connection(ConnectionStatus::Reconnecting { attempt: 1 });
        state.tick(1_002_000);
        assert!(state.is_reconnecting());
        state.load_failed("connection refused");
        assert!(state.is_reconnecting());
        assert_eq!(state.connection_error(), None);
        assert_eq!(state.features.shell.toasts.len(), 1);
    }

    #[test]
    fn disconnect_clears_ws_streams_and_resync_reloads_open_views() {
        let mut state = live();
        let mut bundle = StateSnapshotBundle::default();
        bundle.orchestrator.tasks.push(roger_protocol::OrchTask {
            id: "otask_open".into(),
            title: "Open thread".into(),
            status: roger_protocol::OrchTaskStatus::Running,
            ..Default::default()
        });
        bundle.orchestrator.artifacts.push(roger_protocol::OrchArtifact {
            id: "oart_open".into(),
            task_id: "otask_open".into(),
            title: "Plan".into(),
            kind: "doc".into(),
            ..Default::default()
        });
        state.apply_bootstrap(bundle.clone());
        state.set_connection(ConnectionStatus::Connected);
        state.inspector_task_id = Some("otask_open".into());
        state.inspector_tab = roger_core::InspectorTab::Artifacts;
        state.features.artifacts.open = Some("oart_open".into());
        state.features.artifacts.contents.insert(
            "oart_open".into(),
            roger_protocol::ArtifactContentResponse::default(),
        );
        state.receive_stream_snapshot(roger_protocol::ActiveStreamSnapshot {
            chat_id: "c1".into(),
            content: "partial".into(),
            ..Default::default()
        });
        assert!(!state.features.chats.live.is_empty());
        state.set_connection(ConnectionStatus::Reconnecting { attempt: 1 });
        assert!(state.features.chats.live.is_empty());

        state.pending_effects.clear();
        state.requests = Default::default();
        state.features.settings.models = Some(Default::default());
        state.resync_after_reconnect(bundle);
        assert!(!state.features.artifacts.contents.contains_key("oart_open"));
        assert!(state.pending_effects.iter().any(|e| matches!(
            e,
            BackendEffect::Api(cmd) if matches!(
                cmd.as_ref(),
                roger_protocol::ApiCommand::Task(roger_protocol::TaskCommand::Detail { task_id })
                    if task_id == "otask_open"
            )
        )));
        assert!(state.pending_effects.iter().any(|e| matches!(
            e,
            BackendEffect::Api(cmd) if matches!(
                cmd.as_ref(),
                roger_protocol::ApiCommand::Artifact(roger_protocol::ArtifactCommand::Content { artifact_id })
                    if artifact_id == "oart_open"
            )
        )));
        assert!(state.pending_effects.iter().any(|e| matches!(
            e,
            BackendEffect::Api(cmd) if matches!(
                cmd.as_ref(),
                roger_protocol::ApiCommand::Settings(roger_protocol::SettingsCommand::ProviderLimits {})
            )
        )));
    }
}
