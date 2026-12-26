use crate::logic::threads::artifacts::sort_artifacts_newest_first;
use crate::{AppState, BackendEffect};
use roger_core::ArtifactsAction;
use roger_protocol::{
    ArtifactCommand, ArtifactContentResponse, OrchArtifact, OrchArtifactAnnotation,
    OrchArtifactRevision,
    OrchPlanChangeSummary, RunCommand, Sandbox, SandboxListResponse, SandboxStatus,
    UpdateArtifactBody,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const SANDBOX_START_POLL_MS: i64 = 2_000;
const SANDBOX_HEARTBEAT_MS: i64 = 60_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactsState {
    pub open: Option<String>,
    pub contents: HashMap<String, ArtifactContentResponse>,
    /// Unsaved edits.
    pub drafts: HashMap<String, String>,
    pub revisions: HashMap<String, Vec<OrchArtifactRevision>>,
    pub annotations: HashMap<String, Vec<OrchArtifactAnnotation>>,
    pub change_summaries: HashMap<String, OrchPlanChangeSummary>,
    pub sandboxes: SandboxListResponse,
    pub rail: bool,
}

impl ArtifactsState {
    pub fn sandbox_for(&self, artifact_id: &str) -> Option<&Sandbox> {
        self.sandboxes
            .sandboxes
            .iter()
            .find(|sandbox| sandbox.artifact_id == artifact_id)
    }
}

impl AppState {
    pub(crate) fn apply_artifacts(&mut self, action: ArtifactsAction) -> Option<BackendEffect> {
        match action {
            ArtifactsAction::Open(artifact_id) => {
                self.features.artifacts.open = Some(artifact_id.clone());
                self.enqueue(ArtifactCommand::Annotations {
                    artifact_id: artifact_id.clone(),
                });
                if self.artifact_text(&artifact_id).is_none() {
                    return self.request(ArtifactCommand::Content { artifact_id });
                }
                None
            }
            ArtifactsAction::Edit { artifact_id, text } => {
                self.features.artifacts.drafts.insert(artifact_id, text);
                None
            }
            ArtifactsAction::Save(artifact_id) => {
                let content = self.features.artifacts.drafts.get(&artifact_id)?.clone();
                self.request(ArtifactCommand::Update {
                    artifact_id,
                    body: UpdateArtifactBody {
                        content: Some(content),
                        sync_to_file: Some(true),
                        ..Default::default()
                    },
                })
            }
            ArtifactsAction::Discard(artifact_id) => {
                self.features.artifacts.drafts.remove(&artifact_id);
                None
            }
            ArtifactsAction::SetRail(open) => {
                self.features.artifacts.rail = open;
                None
            }
        }
    }

    /// An artifact's saved text, from the record itself or the file it points at.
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

    pub(crate) fn poll_sandboxes(&mut self) {
        let sandboxes: Vec<(String, SandboxStatus)> = self
            .features
            .artifacts
            .sandboxes
            .sandboxes
            .iter()
            .map(|sandbox| (sandbox.id.clone(), sandbox.status))
            .collect();
        for (id, status) in sandboxes {
            match status {
                SandboxStatus::Starting => {
                    if self.poll_due(&format!("sandbox:{id}"), SANDBOX_START_POLL_MS) {
                        self.enqueue(RunCommand::GetSandbox { id });
                    }
                }
                // why: the backend stops a preview nobody is looking at.
                SandboxStatus::Ready => {
                    let on_screen = self.features.artifacts.sandboxes.sandboxes.iter().any(|s| {
                        s.id == id
                            && self.features.artifacts.open.as_deref() == Some(&s.artifact_id)
                    });
                    if on_screen
                        && !self.read_only
                        && self.poll_due(&format!("sandbox:{id}"), SANDBOX_HEARTBEAT_MS)
                    {
                        self.enqueue(RunCommand::HeartbeatSandbox { id });
                    }
                }
                SandboxStatus::Failed | SandboxStatus::Unknown => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
