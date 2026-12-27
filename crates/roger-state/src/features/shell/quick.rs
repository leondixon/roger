use crate::features::composer::LAUNCHER_DRAFT;
use crate::logic::integrations::mcp_setup::is_mcp_secret_message;
use crate::{AppState, BackendEffect};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickMessage {
    pub text: String,
    pub project: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickEntry {
    pub sending: bool,
    pub error: Option<String>,
    pub picking: bool,
    submission: Option<QuickMessage>,
    // why: only the main window sets these two; quick entry's own window never sends.
    watched: Option<String>,
    outcome: Option<Result<(), String>>,
}

impl AppState {
    pub(crate) fn begin_quick_send(&mut self) {
        let text = self.composer_text.trim();
        if text.is_empty() || self.features.shell.quick.sending {
            return;
        }
        let submission = QuickMessage {
            text: text.to_string(),
            project: self.selected_project.clone(),
        };
        let quick = &mut self.features.shell.quick;
        quick.sending = true;
        quick.error = None;
        quick.picking = false;
        quick.submission = Some(submission);
        self.bump_rev();
    }

    pub fn keep_quick_entry(&mut self, previous: AppState) {
        let held = previous.features.shell.quick;
        if held.sending || !previous.composer_text.trim().is_empty() {
            self.selected_project = previous.selected_project;
        }
        self.composer_text = previous.composer_text;
        self.features.shell.quick = QuickEntry {
            error: None,
            picking: false,
            ..held
        };
    }

    pub fn awaits_quick_send(&self) -> bool {
        let quick = &self.features.shell.quick;
        quick.watched.is_some() || quick.outcome.is_some()
    }

    pub fn take_quick_submission(&mut self) -> Option<QuickMessage> {
        self.features.shell.quick.submission.take()
    }

    pub fn finish_quick_send(&mut self, result: Result<(), String>) {
        let quick = &mut self.features.shell.quick;
        quick.sending = false;
        match result {
            Ok(()) => {
                quick.error = None;
                self.composer_text.clear();
            }
            Err(error) => quick.error = Some(error),
        }
        self.bump_rev();
    }

    fn quick_blocker(&self, text: &str) -> Option<&'static str> {
        if is_mcp_secret_message(text) {
            Some("Not sent: that looks like an API key. Ask for the MCP server without it.")
        } else if self.read_only {
            Some("Not sent: Roger is read-only")
        } else if !self.connection.is_connected() || self.chat.is_none() {
            Some("Not sent: Roger isn't connected yet")
        } else {
            None
        }
    }

    pub fn send_quick_entry(&mut self, message: QuickMessage) -> Option<BackendEffect> {
        if let Some(blocker) = self.quick_blocker(&message.text) {
            self.features.shell.quick.outcome = Some(Err(blocker.to_string()));
            return None;
        }
        let draft = std::mem::replace(&mut self.composer_text, message.text);
        let project = std::mem::replace(&mut self.selected_project, message.project);
        let autonomous = std::mem::take(&mut self.autonomous_mode);
        let turbo = std::mem::take(&mut self.turbo_mode);
        let composer = &mut self.features.composer;
        let extras = composer.extras.remove(LAUNCHER_DRAFT);
        let loop_config = composer.loop_config.take();
        let node_id = composer.node_id.take();
        let reply_card_id = composer.reply_card_id.take();
        let last_id = composer.last_id;

        let effect = self.submit_launcher();

        self.composer_text = draft;
        self.selected_project = project;
        self.autonomous_mode = autonomous;
        self.turbo_mode = turbo;
        let composer = &mut self.features.composer;
        if let Some(extras) = extras {
            composer.extras.insert(LAUNCHER_DRAFT.to_string(), extras);
        }
        composer.loop_config = loop_config;
        composer.node_id = node_id;
        composer.reply_card_id = reply_card_id;

        let turn = format!("turn-{}", composer.last_id);
        let quick = &mut self.features.shell.quick;
        let starting = composer.sending.as_ref().is_some_and(|m| m.id == turn);
        if composer.last_id == last_id {
            quick.outcome = Some(Err("Not sent".to_string()));
        } else if starting {
            quick.watched = Some(turn);
        } else {
            // why: a queued message is shown and kept by the main window from here on.
            quick.outcome = Some(Ok(()));
        }
        effect
    }

    pub(crate) fn settle_quick_send(&mut self, turn: &str, result: Result<(), String>) -> bool {
        let quick = &mut self.features.shell.quick;
        if quick.watched.as_deref() != Some(turn) {
            return false;
        }
        quick.watched = None;
        quick.outcome = Some(result);
        true
    }

    pub fn take_quick_outcome(&mut self) -> Option<Result<(), String>> {
        self.features.shell.quick.outcome.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{ShellAction, UiAction, ViewMode};
    use roger_protocol::{StreamCommand, StreamTarget};

    fn main_window() -> AppState {
        let mut state = AppState::demo();
        state.connection = crate::ConnectionStatus::Connected;
        state.composer_text = "half written".into();
        state.autonomous_mode = true;
        state
    }

    fn message() -> QuickMessage {
        QuickMessage {
            text: "fix the\nfooter".into(),
            project: Some("p1".into()),
        }
    }

    fn sent_content(effect: Option<BackendEffect>) -> String {
        let Some(BackendEffect::Stream(command)) = effect else {
            panic!("nothing was sent: {effect:?}");
        };
        let StreamCommand::Orchestrator { body, .. } = *command else {
            panic!("not sent to Roger: {command:?}");
        };
        body.content
    }

    fn target(state: &AppState) -> StreamTarget {
        StreamTarget::Orchestrator {
            chat_id: state.chat.as_ref().unwrap().id.clone(),
        }
    }

    #[test]
    fn the_quick_window_keeps_its_text_until_it_hears_back() {
        let mut state = AppState {
            view_mode: ViewMode::QuickEntry,
            composer_text: " first\nsecond ".into(),
            ..AppState::demo()
        };
        state.apply_action(ShellAction::QuickRepository(Some("p1".into())).into());
        assert_eq!(state.apply_action(UiAction::SubmitComposer), None);
        assert!(state.features.shell.quick.sending);
        assert_eq!(
            state.take_quick_submission(),
            Some(QuickMessage {
                text: "first\nsecond".into(),
                project: Some("p1".into()),
            })
        );
        state.apply_action(UiAction::SubmitComposer);
        assert_eq!(state.take_quick_submission(), None);

        state.finish_quick_send(Err("Not sent: no network".into()));
        assert_eq!(state.composer_text, " first\nsecond ");
        assert!(!state.features.shell.quick.sending);
        state.finish_quick_send(Ok(()));
        assert_eq!(state.composer_text, "");
        assert_eq!(state.features.shell.quick.error, None);
    }

    #[test]
    fn showing_quick_entry_again_keeps_what_it_held() {
        let held = AppState {
            composer_text: "half".into(),
            selected_project: Some("p2".into()),
            ..AppState::demo()
        };
        let mut shown = main_window();
        shown.keep_quick_entry(held);
        assert_eq!(shown.composer_text, "half");
        assert_eq!(shown.selected_project.as_deref(), Some("p2"));

        let mut shown = main_window();
        shown.selected_project = Some("p1".into());
        shown.keep_quick_entry(AppState::demo());
        assert_eq!(shown.composer_text, "");
        assert_eq!(shown.selected_project.as_deref(), Some("p1"));
    }

    #[test]
    fn the_main_window_sends_only_the_message_and_keeps_its_own_draft() {
        let mut state = main_window();
        let content = sent_content(state.send_quick_entry(message()));
        assert!(content.contains("fix the\nfooter"), "{content}");
        assert!(!content.contains("Autonomous"), "{content}");
        assert_eq!(state.composer_text, "half written");
        assert!(state.autonomous_mode);
        assert_eq!(state.selected_project, None);
        assert_eq!(state.take_quick_outcome(), None);
    }

    #[test]
    fn a_refused_send_is_reported_to_quick_entry_and_not_to_the_launcher() {
        let mut state = main_window();
        state.send_quick_entry(message());
        let target = target(&state);
        state.apply_stream_end(
            &target,
            Err(crate::client::ApiError::local("agent is gone")),
        );
        assert_eq!(
            state.take_quick_outcome(),
            Some(Err("Not sent: agent is gone".into()))
        );
        assert_eq!(state.composer_text, "half written");
    }

    #[test]
    fn nothing_is_sent_while_roger_cannot_take_it() {
        let mut state = main_window();
        state.connection = crate::ConnectionStatus::Offline("down".into());
        assert_eq!(state.send_quick_entry(message()), None);
        assert_eq!(
            state.take_quick_outcome(),
            Some(Err("Not sent: Roger isn't connected yet".into()))
        );
        assert_eq!(state.composer_text, "half written");
    }
}
