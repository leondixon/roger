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
        let has_payload = |artifact: &&OrchArtifact| {
            artifact
                .content
                .as_deref()
                .is_some_and(|c| !c.trim().is_empty())
                || artifact
                    .path
                    .as_deref()
                    .is_some_and(|p| !p.trim().is_empty())
        };
        let find_kind = |kind: &str| {
            let matching = |artifact: &&OrchArtifact| artifact.kind == kind && has_payload(artifact);
            self.artifacts_for_decision(decision_id)
                .into_iter()
                .find(matching)
                .or_else(|| self.artifacts_for_task(task_id).into_iter().find(matching))
        };
        find_kind("spec").or_else(|| find_kind("doc"))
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
