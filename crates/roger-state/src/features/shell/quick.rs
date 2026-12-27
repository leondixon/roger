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
