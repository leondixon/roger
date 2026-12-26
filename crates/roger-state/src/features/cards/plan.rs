use crate::{AppState, DeckCardKind};
use roger_core::CanvasMode;
use roger_protocol::{ArtifactCommand, OrchArtifact, PlanCommand};

impl AppState {
    pub fn queued_plan_reply(&self, reply_id: &str) -> Option<&str> {
        self.features
            .cards
            .plan_reply_queue
            .get(reply_id)
            .map(|(text, _)| text.as_str())
    }

    pub fn plan_artifact(&self, decision_id: &str, task_id: &str) -> Option<&OrchArtifact> {
        let spec = |artifact: &&OrchArtifact| artifact.kind == "spec";
        let of_decision = self
            .artifacts_for_decision(decision_id)
            .into_iter()
            .find(spec);
        of_decision.or_else(|| self.artifacts_for_task(task_id).into_iter().find(spec))
    }

    pub(crate) fn load_plan_document(&mut self) {
        if self.connection.is_demo() || self.canvas_mode != CanvasMode::Cards {
            return;
        }
        let Some(card) = self.selected_deck_card() else {
            return;
        };
        if card.kind != DeckCardKind::Plan {
            return;
        }
        let decision_id = card.decision_id.as_deref().unwrap_or_default();
        if self.connection.is_live() && !self.features.cards.listed_side_chats.contains(decision_id)
        {
            let listed = &mut self.features.cards.listed_side_chats;
            listed.insert(decision_id.to_string());
            self.enqueue(PlanCommand::ListSideChats {
                decision_id: decision_id.to_string(),
            });
        }
        self.load_ticket_context(&card.task_id);
        self.refresh_plan_view(decision_id, &card.task_id, &card.title);
        let Some(artifact) = self.plan_artifact(decision_id, &card.task_id) else {
            return;
        };
        let artifact_id = artifact.id.clone();
        if self.artifact_text(&artifact_id).is_some()
            || self.features.artifacts.contents.contains_key(&artifact_id)
        {
            return;
        }
        let command = ArtifactCommand::Content { artifact_id };
        if !self.is_loading(command.clone()) && self.load_error(command.clone()).is_none() {
            self.enqueue(command);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_core::{CanvasMode, UiAction};
    use roger_protocol::{
        ApiCommand, ArtifactCommand, OrchArtifact, OrchDecision, OrchTask, OrchTaskStatus,
    };

    #[test]
    fn a_plan_on_screen_reads_its_document_once() {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![OrchTask {
            id: "otask_1".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        }];
        state.decisions = vec![OrchDecision {
            id: "odec_1".into(),
            task_id: "otask_1".into(),
            kind: "plan".into(),
            status: "pending".into(),
            ..Default::default()
        }];
        state.artifacts = vec![OrchArtifact {
            id: "art_1".into(),
            task_id: "otask_1".into(),
            kind: "spec".into(),
            path: Some("plan.md".into()),
            ..Default::default()
        }];

        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.apply_action(UiAction::SelectDeckIndex(0));
        state.apply_action(UiAction::SelectDeckIndex(0));

        let reads = state
            .pending_effects
            .iter()
            .filter(|effect| {
                matches!(effect, BackendEffect::Api(command) if matches!(
                    command.as_ref(),
                    ApiCommand::Artifact(ArtifactCommand::Content { artifact_id }) if artifact_id == "art_1"
                ))
            })
            .count();
        assert_eq!(reads, 1);
    }
}
