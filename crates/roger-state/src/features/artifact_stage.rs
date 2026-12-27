use crate::features::cards::ExplainerStatus;
use crate::logic::review::change_guide::review_hunk_count;
use crate::logic::threads::artifacts::{curate_card_artifacts, CurateOptions};
use crate::{ApiError, AppState, BackendEffect, DeckCardKind};
use roger_core::ArtifactStageAction;
use roger_protocol::{
    ApiCommand, ArtifactCommand, ChangeGuideResponse, DecisionCommand, OrchArtifact, RankingState,
    ReviewCommand, TaskCommand,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const GENERATE_FAILED: &str = "Explainer generation failed";
const RETRY_FAILED: &str = "Explainer retry failed";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CardArtifacts {
    pub ids: Vec<String>,
    pub hidden: usize,
    pub latest: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactStageState {
    shown: CardArtifacts,
    shown_for: String,
    guide_counts: HashMap<String, usize>,
    guide_read: HashMap<String, String>,
}

impl AppState {
    pub fn card_artifacts(&self, task_id: &str, decision_id: Option<&str>) -> Option<&CardArtifacts> {
        let stage = &self.features.artifact_stage;
        (stage.shown_for == stage_key(task_id, decision_id)).then_some(&stage.shown)
    }

    pub fn artifact_by_id(&self, id: &str) -> Option<&OrchArtifact> {
        self.artifacts.iter().find(|artifact| artifact.id == id)
    }

    pub fn review_guide_count(&self, task_id: &str) -> Option<usize> {
        self.features.artifact_stage.guide_counts.get(task_id).copied()
    }

    pub(crate) fn load_card_artifacts(&mut self) {
        let Some(card) = self.selected_deck_card() else {
            self.features.artifact_stage.shown_for.clear();
            return;
        };
        if card.kind == DeckCardKind::Results {
            self.features.artifact_stage.shown_for.clear();
            let sub_ids: Vec<String> = self
                .result_subthreads(&card.task_id)
                .into_iter()
                .map(|sub| sub.id.clone())
                .collect();
            let test_ids: Vec<String> = self
                .artifacts
                .iter()
                .filter(|a| a.kind == "test_results" && sub_ids.contains(&a.task_id))
                .map(|a| a.id.clone())
                .collect();
            for id in test_ids {
                self.preload_test_results(&id);
            }
            return;
        }
        if !matches!(
            card.kind,
            DeckCardKind::Review
                | DeckCardKind::Audit
                | DeckCardKind::Plan
                | DeckCardKind::Decision
        ) {
            self.features.artifact_stage.shown_for.clear();
            return;
        }
        let decision_id = card.decision_id.as_deref();
        let curated = curate_card_artifacts(&CurateOptions {
            task_artifacts: &self.artifacts,
            task_id: Some(&card.task_id),
            decision_id,
            ..CurateOptions::default()
        });
        let test_ids: Vec<String> = curated
            .visible
            .iter()
            .filter(|a| a.kind == "test_results")
            .map(|a| a.id.clone())
            .collect();
        let shown = CardArtifacts {
            ids: curated.visible.iter().map(|a| a.id.clone()).collect(),
            hidden: curated.hidden_count,
            latest: curated.all.first().map(|a| a.id.clone()),
        };
        let stage = &mut self.features.artifact_stage;
        stage.shown = shown;
        stage.shown_for = stage_key(&card.task_id, decision_id);
        for id in test_ids {
            self.preload_test_results(&id);
        }
    }

    fn preload_test_results(&mut self, artifact_id: &str) {
        if self.artifact_text(artifact_id).is_some() {
            self.sync_test_results(artifact_id);
            return;
        }
        let has_path = self
            .artifact_by_id(artifact_id)
            .and_then(|a| a.path.as_deref())
            .is_some_and(|p| !p.trim().is_empty());
        if has_path && !self.features.artifacts.contents.contains_key(artifact_id) {
            self.enqueue(ArtifactCommand::Content {
                artifact_id: artifact_id.to_string(),
            });
        }
    }

    pub(crate) fn load_guide_count(&mut self, task_id: &str, version: &str) {
        let read = &mut self.features.artifact_stage.guide_read;
        if read.get(task_id).is_some_and(|known| known == version) {
            return;
        }
        read.insert(task_id.to_string(), version.to_string());
        self.features.artifact_stage.guide_counts.remove(task_id);
        self.enqueue(ReviewCommand::Guide {
            task_id: task_id.to_string(),
        });
    }

    pub(crate) fn count_guide(&mut self, task_id: &str, guide: &ChangeGuideResponse) {
        let settled = !matches!(
            guide.review.state,
            RankingState::NotGenerated | RankingState::Pending
        );
        let counts = &mut self.features.artifact_stage.guide_counts;
        if guide.available && settled {
            counts.insert(task_id.to_string(), review_hunk_count(&guide.review));
        } else {
            counts.remove(task_id);
        }
    }

    pub(crate) fn apply_artifact_stage(
        &mut self,
        action: ArtifactStageAction,
    ) -> Option<BackendEffect> {
        match action {
            ArtifactStageAction::GenerateExplainer(task_id) => {
                let known = self.features.cards.explainers_by_task.get(&task_id);
                if known.is_some_and(ExplainerStatus::is_running) {
                    return None;
                }
                let effect = self.request(TaskCommand::GenerateExplainer {
                    task_id: task_id.clone(),
                })?;
                let explainers = &mut self.features.cards.explainers_by_task;
                explainers.insert(task_id, explainer("queued", None));
                Some(effect)
            }
            ArtifactStageAction::RetryPlanExplainer(decision_id) => {
                let known = self.features.cards.explainers_by_decision.get(&decision_id);
                if known.is_some_and(ExplainerStatus::is_running) {
                    return None;
                }
                let effect = self.request(DecisionCommand::RetryExplainer {
                    decision_id: decision_id.clone(),
                })?;
                let explainers = &mut self.features.cards.explainers_by_decision;
                explainers.insert(decision_id, explainer("queued", None));
                Some(effect)
            }
        }
    }

    pub(crate) fn explainer_failed(&mut self, command: &ApiCommand, error: &ApiError) -> bool {
        let message = error.message.trim();
        let reason = |fallback: &str| {
            let reason = if message.is_empty() { fallback } else { message };
            explainer("failed", Some(reason.to_string()))
        };
        let cards = &mut self.features.cards;
        match command {
            ApiCommand::Task(TaskCommand::GenerateExplainer { task_id }) => {
                let status = reason(GENERATE_FAILED);
                cards.explainers_by_task.insert(task_id.clone(), status);
                true
            }
            ApiCommand::Decision(DecisionCommand::RetryExplainer { decision_id }) => {
                let status = reason(RETRY_FAILED);
                cards
                    .explainers_by_decision
                    .insert(decision_id.clone(), status);
                true
            }
            _ => false,
        }
    }
}

fn stage_key(task_id: &str, decision_id: Option<&str>) -> String {
    format!("{task_id}\n{}", decision_id.unwrap_or_default())
}

fn explainer(status: &str, reason: Option<String>) -> ExplainerStatus {
    ExplainerStatus {
        status: status.to_string(),
        reason,
        artifact_id: None,
    }
}
