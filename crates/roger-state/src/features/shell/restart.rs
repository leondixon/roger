use super::ProjectForm;
use crate::features::cards::{ApprovalDraft, DecisionDraft};
use crate::features::composer::{DraftExtras, Outgoing, UploadState};
use crate::AppState;
use roger_core::{InspectorTab, SettingsSection, SetupStep, TextInputTarget, UiAction};
use roger_protocol::OrchLoopConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestartState {
    text: Unsent,
    screen: Screen,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Unsent {
    launcher: String,
    discussion: String,
    fields: HashMap<String, String>,
    chats: HashMap<String, String>,
    threads: HashMap<String, String>,
    cards: HashMap<String, DecisionDraft>,
    approvals: HashMap<String, ApprovalDraft>,
    plan_replies: HashMap<String, String>,
    artifacts: HashMap<String, String>,
    extras: HashMap<String, DraftExtras>,
    queue: Vec<Outgoing>,
    failed: Option<Outgoing>,
    loop_config: Option<OrchLoopConfig>,
    node_id: Option<String>,
    reply_card_id: Option<String>,
    autonomous: bool,
    #[serde(default)]
    turbo: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Screen {
    project: Option<String>,
    card: Option<String>,
    inspector: Option<(String, InspectorTab)>,
    artifact: Option<String>,
    settings: Option<SettingsSection>,
    setup: Option<SetupStep>,
    project_editor: Option<(Option<String>, ProjectForm)>,
    standalone: bool,
    standalone_chat: Option<String>,
    linear: bool,
    slack: bool,
    search: Option<String>,
    typing_in: TextInputTarget,
}

impl AppState {
    pub fn restart_state(&mut self) -> RestartState {
        // why: the fields of the open card and thread are only mirrors of these drafts.
        self.store_card_inputs();
        let composer = &self.features.composer;
        let text = Unsent {
            launcher: self.composer_text.clone(),
            discussion: self.discuss_input_text.clone(),
            fields: self.features.shell.fields.clone(),
            chats: self.features.chats.drafts.clone(),
            threads: self.features.inspector.drafts.clone(),
            cards: self.features.cards.drafts.clone(),
            approvals: self.features.cards.approvals.clone(),
            plan_replies: self.features.cards.plan_reply_drafts.clone(),
            artifacts: self.features.artifacts.drafts.clone(),
            extras: composer.extras.clone(),
            queue: composer.queue.clone(),
            failed: composer.failed.clone(),
            loop_config: composer.loop_config.clone(),
            node_id: composer.node_id.clone(),
            reply_card_id: composer.reply_card_id.clone(),
            autonomous: self.autonomous_mode,
            turbo: self.turbo_mode,
        };
        let shell = &self.features.shell;
        let screen = Screen {
            project: self.selected_project.clone(),
            card: self
                .deck_cards()
                .get(self.selected_deck_index)
                .map(|card| card.id.clone()),
            inspector: self
                .inspector_task_id
                .clone()
                .map(|task| (task, self.inspector_tab)),
            artifact: self.features.artifacts.open.clone(),
            settings: self.settings_open.then_some(self.settings_section),
            setup: self.setup_open.then_some(self.setup_step),
            project_editor: shell
                .project_editor
                .clone()
                .map(|id| (id, shell.project_form.clone())),
            standalone: self.features.chats.standalone_open,
            standalone_chat: self.active_standalone_chat_id.clone(),
            linear: self.linear_pane_open,
            slack: self.slack_panel_open,
            search: shell.search.as_ref().map(|search| search.query.clone()),
            typing_in: self.active_input,
        };
        RestartState { text, screen }
    }

    pub fn restore_unsent(&mut self, restart: &RestartState) {
        let text = restart.text.clone();
        self.composer_text = text.launcher;
        self.discuss_input_text = text.discussion;
        self.features.shell.fields.extend(text.fields);
        self.features.chats.drafts.extend(text.chats);
        self.features.inspector.drafts.extend(text.threads);
        self.features.cards.drafts.extend(text.cards);
        self.features.cards.approvals.extend(text.approvals);
        self.features
            .cards
            .plan_reply_drafts
            .extend(text.plan_replies);
        self.features.artifacts.drafts.extend(text.artifacts);
        let composer = &mut self.features.composer;
        composer.extras.extend(text.extras);
        // why: the upload ended with the old program; failed files offer to try again.
        for attachment in composer
            .extras
            .values_mut()
            .flat_map(|e| &mut e.attachments)
        {
            if attachment.state == UploadState::Uploading {
                attachment.state = UploadState::Failed("Interrupted by the restart".into());
            }
        }
        composer.queue = text.queue;
        composer.failed = text.failed;
        composer.loop_config = text.loop_config;
        composer.node_id = text.node_id;
        composer.reply_card_id = text.reply_card_id;
        self.autonomous_mode = text.autonomous;
        self.turbo_mode = text.turbo;
        self.bump_rev();
    }

    pub fn restore_screen(&mut self, restart: &RestartState) {
        let screen = restart.screen.clone();
        self.selected_project = screen.project;
        self.features.chats.standalone_open = screen.standalone;
        let cards = self.deck_cards();
        if let Some(index) = cards
            .iter()
            .position(|c| Some(&c.id) == screen.card.as_ref())
        {
            self.selected_deck_index = index;
        }
        match screen.inspector {
            Some((task_id, tab)) if self.task_by_id(&task_id).is_some() => {
                self.features.artifacts.open = screen.artifact;
                self.restore_action(UiAction::OpenInspector { task_id, tab });
            }
            _ => self.restore_action(UiAction::CloseInspector),
        }
        if let Some(section) = screen.settings {
            self.restore_action(UiAction::OpenSettings(section));
        }
        if let Some(step) = screen.setup {
            self.restore_action(UiAction::OpenSetup(step));
        }
        if let Some((id, form)) = screen.project_editor {
            self.features.shell.project_editor = Some(id);
            self.features.shell.project_form = form;
        }
        if let Some(chat_id) = screen.standalone_chat.filter(|_| screen.standalone) {
            self.restore_action(UiAction::SelectStandaloneChat(chat_id));
        }
        self.linear_pane_open = screen.linear;
        self.slack_panel_open = screen.slack;
        if let Some(query) = screen.search {
            self.open_search();
            self.set_search_query(query);
        }
        self.active_input = screen.typing_in;
        self.drain_queue();
        self.bump_rev();
    }

    fn restore_action(&mut self, action: UiAction) {
        let effect = self.apply_action(action);
        self.pending_effects.extend(effect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{CardsAction, ShellAction};

    fn typed(state: &mut AppState, id: &str, text: &str) {
        state.apply_action(UiAction::InputChanged {
            id: id.into(),
            text: text.into(),
        });
    }

    #[test]
    fn unsent_text_and_the_open_screen_survive_a_restart() {
        let mut before = AppState::demo();
        let task_id = before.tasks[0].id.clone();
        typed(&mut before, "launcher-input", "ship the\nharbour page");
        typed(&mut before, "project-note", "half a note");
        typed(&mut before, "chat:side", "one more thing");
        before.apply_action(
            CardsAction::SetNote {
                decision_id: "d-1".into(),
                text: "not yet".into(),
            }
            .into(),
        );
        before.apply_action(UiAction::OpenInspector {
            task_id: task_id.clone(),
            tab: InspectorTab::Diff,
        });
        typed(&mut before, "inspector-input", "also the footer");

        let wire = serde_json::to_string(&before.restart_state()).unwrap();
        let restart: RestartState = serde_json::from_str(&wire).unwrap();
        let mut after = AppState::demo();
        after.restore_unsent(&restart);
        after.restore_screen(&restart);

        assert_eq!(after.composer_text, "ship the\nharbour page");
        assert_eq!(after.field_text("project-note"), "half a note");
        assert_eq!(after.features.chats.drafts["side"], "one more thing");
        assert_eq!(after.features.cards.drafts["d-1"].note, "not yet");
        assert_eq!(after.inspector_task_id.as_deref(), Some(task_id.as_str()));
        assert_eq!(after.inspector_tab, InspectorTab::Diff);
        assert_eq!(after.inspector_input_text, "also the footer");
    }

    #[test]
    fn an_open_dialog_keeps_what_was_typed_into_it() {
        let mut before = AppState::demo();
        before.apply_action(ShellAction::OpenProjectEditor(None).into());
        typed(&mut before, super::super::PROJECT_NAME, "Harbour");
        let restart = before.restart_state();
        let mut after = AppState::demo();
        after.restore_screen(&restart);
        assert_eq!(after.features.shell.project_editor, Some(None));
        assert_eq!(after.features.shell.project_form.values.name, "Harbour");
    }

    #[test]
    fn a_file_that_was_uploading_can_be_tried_again() {
        let mut before = AppState::demo();
        before
            .features
            .composer
            .extras
            .entry("launcher".into())
            .or_default()
            .attachments = vec![crate::features::composer::PendingAttachment {
            key: "a1".into(),
            name: "plan.txt".into(),
            path: "/tmp/plan.txt".into(),
            state: UploadState::Uploading,
        }];
        let restart = before.restart_state();
        let mut after = AppState::demo();
        after.restore_unsent(&restart);
        let files = &after.features.composer.extras["launcher"].attachments;
        assert!(
            matches!(files[0].state, UploadState::Failed(_)),
            "{files:?}"
        );
    }

    #[test]
    fn a_thread_that_is_gone_is_not_opened() {
        let mut before = AppState::demo();
        let task_id = before.tasks[0].id.clone();
        before.apply_action(UiAction::OpenInspector {
            task_id: task_id.clone(),
            tab: InspectorTab::Activity,
        });
        let restart = before.restart_state();
        let mut after = AppState::demo();
        after.tasks.retain(|task| task.id != task_id);
        after.restore_screen(&restart);
        assert_eq!(after.inspector_task_id, None);
    }
}
