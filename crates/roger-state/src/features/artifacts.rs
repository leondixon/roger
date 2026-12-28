pub mod design;
pub mod documents;
pub mod image_compare;
pub mod sandbox;
pub mod test_results;

use crate::logic::threads::artifacts::sort_artifacts_newest_first;
use crate::{AppState, BackendEffect};
use roger_core::{ArtifactZoom, ArtifactsAction, NativeAction};
use roger_protocol::{
    ArtifactCommand, ArtifactContentResponse, OrchArtifact, OrchArtifactAnnotation,
    OrchArtifactRevision,
    OrchPlanChangeSummary,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub const ARTIFACT_ZOOM_MIN: u16 = 50;
pub const ARTIFACT_ZOOM_MAX: u16 = 300;
pub const ARTIFACT_ZOOM_STEP: u16 = 25;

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
    pub zoom: Option<u16>,
    pub design: design::DesignView,
    pub sandbox: sandbox::SandboxHost,
    pub failed_videos: HashSet<String>,
    pub documents: documents::DocumentState,
    pub image_compare: Option<image_compare::ImageCompareState>,
    pub test_results: test_results::TestResultsState,
}

const VIDEO_SURFACE: &str = "artifact-video-";
const DIAGRAM_SURFACE: &str = "artifact-diagram-";

pub fn video_surface(artifact_id: &str) -> String {
    format!("{VIDEO_SURFACE}{artifact_id}")
}

pub fn diagram_surface(artifact_id: &str) -> String {
    format!("{DIAGRAM_SURFACE}{artifact_id}")
}

impl AppState {
    pub fn artifact_zoom(&self) -> u16 {
        self.features.artifacts.zoom.unwrap_or(100)
    }

    pub fn artifact_zoom_scale(&self) -> f32 {
        f32::from(self.artifact_zoom()) / 100.0
    }

    pub(crate) fn apply_artifacts(&mut self, action: ArtifactsAction) -> Option<BackendEffect> {
        match action {
            ArtifactsAction::Open(artifact_id) => {
                if self.features.artifacts.open.as_deref() != Some(artifact_id.as_str()) {
                    self.features.files.zoom = None;
                    self.features.artifacts.zoom = None;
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
            ArtifactsAction::Zoom(step) => {
                let current = self.artifact_zoom();
                let next = match step {
                    ArtifactZoom::In => (current + ARTIFACT_ZOOM_STEP).min(ARTIFACT_ZOOM_MAX),
                    ArtifactZoom::Out => current
                        .saturating_sub(ARTIFACT_ZOOM_STEP)
                        .max(ARTIFACT_ZOOM_MIN),
                    ArtifactZoom::Reset => 100,
                };
                self.features.artifacts.zoom = (next != 100).then_some(next);
                if let Some(task_id) = self.inspector_task_id.as_deref() {
                    if let Some(artifact) = self.effective_artifact(task_id) {
                        if self.is_diagram_artifact(&artifact.id) {
                            let message = json!({
                                "type": "roger:diagram-zoom",
                                "action": if step == ArtifactZoom::Reset { "reset" } else { "set" },
                                "scale": f64::from(next) / 100.0,
                            });
                            return Some(BackendEffect::Native(NativeAction::PostWebMessage {
                                surface_id: diagram_surface(&artifact.id),
                                json: message.to_string(),
                            }));
                        }
                    }
                }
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
        if surface_id.starts_with(DIAGRAM_SURFACE) {
            let message: Value = serde_json::from_str(json).unwrap_or_default();
            if message["type"] == "roger:diagram" {
                if let Some(zoom) = message["zoom"].as_u64() {
                    let clamped = (zoom as u16).clamp(20, ARTIFACT_ZOOM_MAX);
                    self.features.artifacts.zoom = (clamped != 100).then_some(clamped);
                }
            }
            return true;
        }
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
