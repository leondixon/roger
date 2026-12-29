//! why: a field's id decides where its text is kept; unknown ids go to [`AppState::field_text`].

use crate::features::composer::LAUNCHER_DRAFT;
use crate::features::shell::PROJECT_FIELD;
use crate::{AppState, BackendEffect};
use roger_core::{ArtifactsAction, CardsAction, SlackAction, TextInputTarget, UiAction};
use roger_protocol::StreamTarget;
use std::path::PathBuf;

const NOTE: &str = "note:";
const STEP_NOTE: &str = "step-note:";
const PLAN_REPLY: &str = "plan-reply:";
const ARTIFACT: &str = "artifact:";
const CHAT: &str = "chat:";
const FILES: &str = "files:";
const SLACK_REPLY: &str = "slack-reply:";
const PROPOSAL_TITLE: &str = "proposal-title:";
const PROPOSAL_PROMPT: &str = "proposal-prompt:";
const TERMINAL_ENV_NAME: &str = "terminal-env-name:";
const TERMINAL_ENV_VALUE: &str = "terminal-env-value:";

pub fn note_field(decision_id: &str) -> String {
    format!("{NOTE}{decision_id}")
}

pub fn step_note_field(decision_id: &str, question_id: &str) -> String {
    format!("{STEP_NOTE}{decision_id}:{question_id}")
}

pub fn plan_reply_field(reply_id: &str) -> String {
    format!("{PLAN_REPLY}{reply_id}")
}

pub fn artifact_field(artifact_id: &str) -> String {
    format!("{ARTIFACT}{artifact_id}")
}

pub fn standalone_tab(chat_id: &str) -> String {
    format!("standalone-tab-{chat_id}")
}

pub fn chat_field(target: &StreamTarget) -> String {
    format!("{CHAT}{}", target.key())
}

pub fn slack_reply_field(slack_id: &str) -> String {
    format!("{SLACK_REPLY}{slack_id}")
}

pub fn files_target(draft: &str) -> String {
    format!("{FILES}{draft}")
}

pub fn proposal_title_field(proposal_id: &str) -> String {
    format!("{PROPOSAL_TITLE}{proposal_id}")
}

pub fn proposal_prompt_field(proposal_id: &str) -> String {
    format!("{PROPOSAL_PROMPT}{proposal_id}")
}

pub fn terminal_env_name_field(card_id: &str) -> String {
    format!("{TERMINAL_ENV_NAME}{card_id}")
}

pub fn terminal_env_value_field(card_id: &str) -> String {
    format!("{TERMINAL_ENV_VALUE}{card_id}")
}

pub fn terminal_title_field(card_id: &str) -> String {
    format!("terminal-title-field:{card_id}")
}

pub(crate) fn parse_terminal_env_name_field(id: &str) -> Option<&str> {
    id.strip_prefix(TERMINAL_ENV_NAME)
}

pub(crate) fn parse_terminal_env_value_field(id: &str) -> Option<&str> {
    id.strip_prefix(TERMINAL_ENV_VALUE)
}

impl AppState {
    pub fn field_text(&self, id: &str) -> &str {
        let fields = &self.features.shell.fields;
        fields.get(id).map_or("", String::as_str)
    }

    pub fn set_field(&mut self, id: impl Into<String>, text: impl Into<String>) {
        self.features.shell.fields.insert(id.into(), text.into());
    }

    pub(crate) fn field_value(&self, id: &str) -> &str {
        match id {
            "launcher-input" => &self.composer_text,
            "discuss-input" => &self.discuss_input_text,
            "inspector-input" => &self.inspector_input_text,
            _ if id.ends_with("-note-input") => {
                if self.card_note_text.is_empty() {
                    &self.plan_note
                } else {
                    &self.card_note_text
                }
            }
            _ => {
                if let Some(decision_id) = id.strip_prefix(NOTE) {
                    self.decision_note(decision_id)
                } else if let Some((decision_id, question_id)) =
                    id.strip_prefix(STEP_NOTE).and_then(|rest| rest.split_once(':'))
                {
                    self.step_note_value(decision_id, question_id)
                } else if let Some(reply_id) = id.strip_prefix(PLAN_REPLY) {
                    let drafts = &self.features.cards.plan_reply_drafts;
                    drafts.get(reply_id).map_or("", String::as_str)
                } else if let Some(target) = id.strip_prefix(CHAT) {
                    let drafts = &self.features.chats.drafts;
                    drafts.get(target).map_or("", String::as_str)
                } else if let Some(value) = self.terminal_field_value(id) {
                    value
                } else {
                    self.field_text(id)
                }
            }
        }
    }

    pub(crate) fn apply_input(&mut self, id: &str, text: String) -> Option<BackendEffect> {
        let text = self.composer_typed(id, text);
        if text.trim().is_empty() {
            self.features.cards.holds.remove(id);
        }
        match id {
            "launcher-input" => {
                self.composer_text = text;
                self.remember_new_thread_draft();
            }
            "discuss-input" => self.discuss_input_text = text,
            "inspector-input" => self.inspector_input_text = text,
            "search-input" => self.set_search_query(text),
            "settings-search" => {
                if self.settings_search_text.is_empty() && !text.is_empty() {
                    self.load_every_settings_section();
                }
                self.settings_search_text.clone_from(&text);
                self.settings_search = text;
            }
            "decision-custom-input" => self.custom_decision_text = text,
            _ if id.ends_with("-note-input") => {
                return self.apply_action_inner(UiAction::PlanNoteInput(text));
            }
            _ => return self.apply_item_input(id, text),
        }
        None
    }

    fn apply_item_input(&mut self, id: &str, text: String) -> Option<BackendEffect> {
        if self.type_in_mcp_field(id, text.clone()) {
            return None;
        }
        if self.type_in_worker_pair_field(id, text.clone()) {
            return None;
        }
        if self.type_in_workspace_repo_field(id, &text) {
            return None;
        }
        if self.type_in_terminal_card_field(id, text.clone()) {
            return None;
        }
        if self.type_in_vault_card_field(id, text.clone()) {
            return None;
        }
        if self.type_in_api_key_field(id, text.clone()) {
            return None;
        }
        if let Some(field) = id.strip_prefix(PROJECT_FIELD) {
            self.type_in_project_form(field, text);
            return None;
        }
        if let Some(decision_id) = id.strip_prefix(NOTE) {
            return self.apply_cards(CardsAction::SetNote {
                decision_id: decision_id.to_string(),
                text,
            });
        }
        if let Some((decision_id, question_id)) =
            id.strip_prefix(STEP_NOTE).and_then(|rest| rest.split_once(':'))
        {
            let is_custom = self.is_option_selected(
                decision_id,
                question_id,
                crate::logic::plan::plan_card::PLAN_OTHER_OPTION_ID,
            );
            let action = if is_custom {
                CardsAction::SetAnswer {
                    decision_id: decision_id.to_string(),
                    question_id: question_id.to_string(),
                    text,
                }
            } else {
                CardsAction::SetAnswerNote {
                    decision_id: decision_id.to_string(),
                    question_id: question_id.to_string(),
                    text,
                }
            };
            return self.apply_cards(action);
        }
        if let Some(reply_id) = id.strip_prefix(PLAN_REPLY) {
            return self.apply_cards(CardsAction::DraftPlanReply {
                reply_id: reply_id.to_string(),
                text,
            });
        }
        if let Some(slack_id) = id.strip_prefix(SLACK_REPLY) {
            return self.apply_slack(SlackAction::Draft {
                id: slack_id.to_string(),
                text,
            });
        }
        if let Some(artifact_id) = id.strip_prefix(ARTIFACT) {
            return self.apply_artifacts(ArtifactsAction::Edit {
                artifact_id: artifact_id.to_string(),
                text,
            });
        }
        if let Some(target) = id.strip_prefix(CHAT) {
            self.features.chats.drafts.insert(target.to_string(), text);
        } else if id == crate::features::settings::field::HUB_ADDRESS {
            return self.on_hub_address_changed(text);
        } else if id == crate::features::settings::field::HUB_TOKEN {
            self.on_hub_token_changed(text);
        } else {
            self.features.shell.fields.insert(id.to_string(), text);
        }
        None
    }

    pub(crate) fn drop_files(&mut self, target: &str, paths: Vec<String>) {
        let draft = match target.strip_prefix(FILES) {
            Some(draft) => Some(draft.to_string()),
            None => match target {
                "launcher-pill" | "launcher-input" => Some(LAUNCHER_DRAFT.to_string()),
                "discuss-composer" => self.discussion_key(),
                "inspector-followup-pill" => self.inspector_task_id.clone(),
                _ => None,
            },
        };
        let Some(draft) = draft else {
            self.set_error_toast_no_autofix("Files can't be attached here");
            return;
        };
        let paths = paths.into_iter().map(PathBuf::from).collect();
        self.attach_files(draft, paths);
    }

    pub fn discussion_key(&self) -> Option<String> {
        let target = match self.discussed() {
            Some((decision_id, question_id)) => StreamTarget::DecisionChat {
                decision_id,
                question_id,
            },
            None => StreamTarget::StandaloneChat {
                chat_id: self.active_standalone_chat()?.id.clone(),
            },
        };
        Some(target.key())
    }

    pub fn typed_draft(&self) -> Option<String> {
        match self.active_input {
            TextInputTarget::Launcher => Some(LAUNCHER_DRAFT.to_string()),
            TextInputTarget::Inspector => self.inspector_task_id.clone(),
            TextInputTarget::Discuss => self.discussion_key(),
            TextInputTarget::CardNote
            | TextInputTarget::SettingsSearch
            | TextInputTarget::CustomDecision => None,
        }
    }
}
