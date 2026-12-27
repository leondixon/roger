pub mod design;
pub mod documents;
pub mod image_compare;
pub mod sandbox;
pub mod test_results;

use crate::logic::threads::artifacts::sort_artifacts_newest_first;
use crate::{AppState, BackendEffect};
use roger_core::ArtifactsAction;
use roger_protocol::{
    ArtifactCommand, ArtifactContentResponse, OrchArtifact, OrchArtifactAnnotation,
    OrchArtifactRevision,
    OrchPlanChangeSummary,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactsState {
    pub open: Option<String>,
    pub contents: HashMap<String, ArtifactContentResponse>,
    pub drafts: HashMap<String, String>,
    pub revisions: HashMap<String, Vec<OrchArtifactRevision>>,
    pub annotations: HashMap<String, Vec<OrchArtifactAnnotation>>,
    pub change_summaries: HashMap<String, OrchPlanChangeSummary>,
    pub rail: bool,
    pub design: design::DesignView,
    pub sandbox: sandbox::SandboxHost,
    pub failed_videos: HashSet<String>,
    pub documents: documents::DocumentState,
    pub image_compare: Option<image_compare::ImageCompareState>,
    pub test_results: test_results::TestResultsState,
}

const VIDEO_SURFACE: &str = "artifact-video-";

pub fn video_surface(artifact_id: &str) -> String {
    format!("{VIDEO_SURFACE}{artifact_id}")
}

impl AppState {
    pub(crate) fn apply_artifacts(&mut self, action: ArtifactsAction) -> Option<BackendEffect> {
        match action {
            ArtifactsAction::Open(artifact_id) => {
                if self.features.artifacts.open.as_deref() != Some(artifact_id.as_str()) {
                    self.features.files.zoom = None;
                }
                self.reset_test_results_on_switch(&artifact_id);
                self.features.artifacts.open = Some(artifact_id.clone());
                self.load_document(&artifact_id);
                self.sync_test_results(&artifact_id);
                self.enqueue(ArtifactCommand::Annotations {
                    artifact_id: artifact_id.clone(),
                });
                self.open_sandbox(&artifact_id);
                if self.artifact_text(&artifact_id).is_none() {
                    return self.request(ArtifactCommand::Content { artifact_id });
                }
                None
            }
            ArtifactsAction::Edit { artifact_id, text } => {
                self.edit_document(artifact_id.clone(), text);
                self.sync_design_content(&artifact_id);
                None
            }
            ArtifactsAction::SetRail(open) => {
                self.features.artifacts.rail = open;
                None
            }
            ArtifactsAction::Save(artifact_id) => self.save_document(&artifact_id),
            ArtifactsAction::Discard(artifact_id) => {
                let effect = self.discard_draft(&artifact_id);
                self.sync_design_content(&artifact_id);
                effect
            }
            ArtifactsAction::Document(action) => {
                let effect = self.apply_document(action);
                if let Some(shown) = self.shown_design() {
                    self.sync_design_content(&shown);
                    self.sync_design_pins(&shown);
                }
                effect
            }
            ArtifactsAction::Sandbox(step) => {
                self.step_sandbox(step);
                None
            }
            ArtifactsAction::ImageCompare(action) => {
                self.apply_image_compare(action);
                None
            }
            ArtifactsAction::TestResults(action) => self.apply_test_results(action),
            canvas => self.apply_design(canvas),
        }
    }

    pub(crate) fn artifact_page_message(&mut self, surface_id: &str, json: &str) -> bool {
        let Some(artifact_id) = surface_id.strip_prefix(VIDEO_SURFACE) else {
            return self.design_message(surface_id, json);
        };
        let message: Value = serde_json::from_str(json).unwrap_or_default();
        if message["type"] == "roger:media" && message["state"] == "error" {
            let failed = &mut self.features.artifacts.failed_videos;
            failed.insert(artifact_id.to_string());
        }
        true
    }

    pub fn resolve_artifact_target(
        &self,
        target: &str,
        task_id: Option<&str>,
    ) -> Option<&OrchArtifact> {
        if let Some(found) = self.artifacts.iter().find(|a| a.id == target) {
            return Some(found);
        }
        let named = self.artifacts.iter().filter(|artifact| {
            task_id.is_none_or(|tid| artifact.task_id == tid)
                && artifact.metadata.get("ref").and_then(Value::as_str) == Some(target)
        });
        sort_artifacts_newest_first(named).first().copied()
    }

    pub fn effective_artifact(&self, task_id: &str) -> Option<&OrchArtifact> {
        let of_task = || self.artifacts.iter().filter(|a| a.task_id == task_id);
        let open = self.features.artifacts.open.as_deref();
        of_task()
            .find(|artifact| Some(artifact.id.as_str()) == open)
            .or_else(|| sort_artifacts_newest_first(of_task()).first().copied())
    }

    pub fn artifact_text(&self, artifact_id: &str) -> Option<&str> {
        let recorded = self
            .artifacts
            .iter()
            .find(|artifact| artifact.id == artifact_id)
            .and_then(|artifact| artifact.content.as_deref())
            .filter(|content| !content.is_empty());
        recorded.or_else(|| {
            let loaded = self.features.artifacts.contents.get(artifact_id)?;
            loaded.content.as_deref()
        })
    }
}
