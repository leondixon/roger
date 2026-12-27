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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ApiError;
    use roger_protocol::ApiCommand;
    use roger_core::{InspectorAction, InspectorTab, UiAction};
    use serde_json::json;

    fn artifact(id: &str, task: &str, kind: &str, created: &str) -> OrchArtifact {
        serde_json::from_value(json!({
            "id": id, "task_id": task, "kind": kind, "title": id, "created_at": created
        }))
        .unwrap()
    }

    fn state() -> AppState {
        let tasks = ["a", "b"].map(|id| {
            serde_json::from_value(json!({ "id": id, "title": id, "project_id": "p" })).unwrap()
        });
        AppState {
            tasks: tasks.into_iter().collect(),
            artifacts: vec![
                artifact("old", "a", "doc", "2026-12-01T00:00:00Z"),
                artifact("new", "a", "doc", "2026-12-02T00:00:00Z"),
                artifact("other", "b", "doc", "2026-12-03T00:00:00Z"),
                artifact("changes", "b", "diff", "2026-12-04T00:00:00Z"),
            ],
            ..AppState::default()
        }
    }

    fn show(state: &mut AppState, id: &str) {
        state.apply_action(UiAction::from(InspectorAction::ShowArtifact(id.into())));
    }

    #[test]
    fn the_newest_artifact_shows_until_another_of_the_thread_is_opened() {
        let mut state = state();
        assert_eq!(state.effective_artifact("a").unwrap().id, "new");
        show(&mut state, "old");
        assert_eq!(state.effective_artifact("a").unwrap().id, "old");
        assert_eq!(state.effective_artifact("b").unwrap().id, "changes");
    }

    #[test]
    fn showing_an_artifact_opens_its_thread_on_the_matching_tab() {
        let mut state = state();
        show(&mut state, "other");
        assert_eq!(state.inspector_task_id.as_deref(), Some("b"));
        assert_eq!(state.inspector_tab, InspectorTab::Artifacts);
        assert_eq!(state.effective_artifact("b").unwrap().id, "other");
        show(&mut state, "changes");
        assert_eq!(state.inspector_tab, InspectorTab::Diff);
    }

    #[test]
    fn an_unknown_artifact_changes_nothing() {
        let mut state = state();
        show(&mut state, "gone");
        assert_eq!(state.inspector_task_id, None);
        assert_eq!(state.features.artifacts.open, None);
    }

    #[test]
    fn the_rail_opens_and_closes() {
        let mut state = state();
        state.apply_action(UiAction::from(ArtifactsAction::SetRail(true)));
        assert!(state.features.artifacts.rail);
        state.apply_action(UiAction::from(ArtifactsAction::SetRail(false)));
        assert!(!state.features.artifacts.rail);
    }

    #[test]
    fn a_missing_image_is_said_in_place_and_other_files_still_report() {
        let mut state = state();
        state.artifacts = vec![
            artifact("shot", "a", "image", "2026-01-01"),
            artifact("notes", "a", "plan", "2026-01-01"),
        ];
        let gone = |id: &str| {
            ApiCommand::from(ArtifactCommand::Content {
                artifact_id: id.into(),
            })
        };
        assert!(state.failure_handled(&gone("shot"), &ApiError::local("gone")));
        assert!(!state.failure_handled(&gone("notes"), &ApiError::local("gone")));
    }
}
