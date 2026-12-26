use crate::fields::artifact_field;
use crate::logic::plan::plan_card::is_plan_decision;
use crate::{AppState, BackendEffect};
use roger_core::UiCommand;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanEdit {
    pub decision_id: String,
    pub artifact_id: String,
    pub preview: bool,
}

impl AppState {
    pub(crate) fn edit_plan(&mut self, decision_id: &str) -> Option<BackendEffect> {
        let task_id = self.decision_by_id(decision_id)?.task_id.clone();
        let artifact_id = self.plan_artifact(decision_id, &task_id)?.id.clone();
        self.features
            .chats
            .active_plan_side_chat
            .remove(decision_id);
        self.features.cards.open_plan_reply.remove(decision_id);
        let id = artifact_field(&artifact_id);
        self.features.cards.plan_edit = Some(PlanEdit {
            decision_id: decision_id.to_string(),
            artifact_id,
            preview: false,
        });
        Some(BackendEffect::Ui(UiCommand::Focus { id }))
    }

    pub(crate) fn toggle_plan_preview(&mut self) {
        if let Some(edit) = self.features.cards.plan_edit.as_mut() {
            edit.preview = !edit.preview;
        }
    }

    pub(crate) fn cancel_plan_edit(&mut self) -> Option<BackendEffect> {
        let edit = self.features.cards.plan_edit.take()?;
        self.discard_draft(&edit.artifact_id)
    }

    pub(crate) fn close_saved_plan_edit(&mut self, artifact_id: &str) {
        let saved = !self.is_artifact_dirty(artifact_id);
        self.features
            .cards
            .plan_edit
            .take_if(|edit| saved && edit.artifact_id == artifact_id);
    }

    /// why: approving builds from the saved plan, which would drop the unsaved text unseen.
    pub(crate) fn hold_for_plan_edit(&mut self, decision_id: &str) -> bool {
        let Some(decision) = self.decision_by_id(decision_id) else {
            return false;
        };
        if !is_plan_decision(decision) {
            return false;
        }
        let edit = self.features.cards.plan_edit.as_ref();
        let edited = edit
            .filter(|edit| edit.decision_id == decision_id)
            .map(|edit| edit.artifact_id.clone());
        let preview = edit.is_some_and(|edit| edit.preview);
        let latest = self
            .plan_artifact(decision_id, &decision.task_id)
            .map(|artifact| artifact.id.clone());
        let mut candidates = edited.into_iter().chain(latest);
        let Some(artifact_id) = candidates.find(|id| self.is_artifact_dirty(id)) else {
            return false;
        };
        self.features.cards.plan_edit = Some(PlanEdit {
            decision_id: decision_id.to_string(),
            artifact_id,
            preview,
        });
        self.plan_step = 0;
        self.set_warning_toast("Save or cancel your plan edits before approving");
        true
    }
}
