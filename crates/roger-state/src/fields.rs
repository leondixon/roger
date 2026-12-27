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

impl AppState {
    pub fn field_text(&self, id: &str) -> &str {
        let fields = &self.features.shell.fields;
        fields.get(id).map_or("", String::as_str)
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
            "launcher-input" => self.composer_text = text,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::composer::UploadState;
    use roger_core::{
        ComposerAction, DocumentsAction, MdEvent, NativeAction, NativeEvent, PickedFile,
        ShellAction, UiCommand,
    };

    fn live() -> AppState {
        let mut state = AppState::demo();
        state.connection = crate::ConnectionStatus::Connected;
        state
    }

    fn typed(state: &mut AppState, id: &str, text: &str) {
        state.apply_action(UiAction::InputChanged {
            id: id.into(),
            text: text.into(),
        });
    }

    fn event(event: MdEvent) -> UiAction {
        DocumentsAction::Event {
            document: "doc".into(),
            task_id: Some("otask_pfs_9".into()),
            event,
        }
        .into()
    }

    #[test]
    fn every_field_keeps_its_own_text() {
        let mut state = AppState::demo();
        let chat = StreamTarget::StandaloneChat {
            chat_id: "c1".into(),
        };
        typed(&mut state, "launcher-input", "launch");
        state.apply_action(ShellAction::OpenSearch.into());
        typed(&mut state, "search-input", "find");
        typed(&mut state, &chat_field(&chat), "side");
        typed(&mut state, &note_field("other-decision"), "note");
        typed(&mut state, "project-name", "Shop");
        assert_eq!(state.composer_text, "launch");
        let search = state.features.shell.search.as_ref().expect("open");
        assert_eq!(search.query, "find");
        assert_eq!(state.features.chats.drafts[&chat.key()], "side");
        assert_eq!(state.decision_note("other-decision"), "note");
        assert_eq!(state.field_text("project-name"), "Shop");
        state.apply_action(ShellAction::ClearField("project-name".into()).into());
        assert_eq!(state.field_text("project-name"), "");
    }

    #[test]
    fn files_go_to_the_draft_they_were_dropped_on() {
        let mut state = live();
        state.apply_action(UiAction::DropFiles {
            target: files_target("otask_1"),
            paths: vec!["/tmp/a.png".into()],
        });
        let effects = state.take_effects();
        assert!(matches!(
            effects.as_slice(),
            [BackendEffect::Upload { draft, .. }] if draft == "otask_1"
        ));
        assert!(!state.features.composer.extras.contains_key(LAUNCHER_DRAFT));
        state.apply_action(UiAction::DropFiles {
            target: "somewhere".into(),
            paths: vec!["/tmp/a.png".into()],
        });
        assert!(state.take_effects().is_empty());
        assert!(state.status_toast.unwrap().contains("can't be attached"));
    }

    #[test]
    fn picked_files_go_to_the_draft_that_asked() {
        let mut state = live();
        let ask = ComposerAction::PickFiles {
            draft: "otask_1".into(),
        };
        let effect = state.apply_action(ask.into());
        assert_eq!(effect, Some(BackendEffect::Native(NativeAction::PickFiles)));
        state.apply_native_event(NativeEvent::FilesPicked(vec![PickedFile {
            path: "/tmp/a.png".into(),
            name: "a.png".into(),
            mime: "image/png".into(),
            size: 1,
            is_image: true,
        }]));
        let attached = &state.features.composer.extras["otask_1"].attachments;
        assert_eq!(attached[0].state, UploadState::Uploading);
    }

    #[test]
    fn a_document_reports_what_the_reader_did() {
        let mut state = live();
        state.tick(1_000);
        let copy = state.apply_action(event(MdEvent::CopyCode {
            block: "doc/1".into(),
            code: "ls".into(),
        }));
        assert_eq!(
            copy,
            Some(BackendEffect::Native(NativeAction::CopyText("ls".into())))
        );
        let copied = |state: &AppState| state.features.documents.view("doc").copied;
        assert_eq!(copied(&state).as_deref(), Some("doc/1"));
        state.tick(5_000);
        assert_eq!(copied(&state), None);

        let shown = state.apply_action(event(MdEvent::ShowAnchor("setup".into())));
        assert_eq!(
            shown,
            Some(BackendEffect::Ui(UiCommand::ScrollIntoView {
                id: "doc#setup".into()
            }))
        );
        state.apply_action(event(MdEvent::OpenStatus("otask_pfs_9".into())));
        assert_eq!(state.inspector_task_id.as_deref(), Some("otask_pfs_9"));
        state.apply_action(event(MdEvent::OpenStatus("NOPE-1".into())));
        assert!(state.status_toast.unwrap().contains("NOPE-1"));
    }
}
