//! State and behaviour of each part of the app, one module per part. Views read these structs and
//! dispatch the matching `FeatureAction`.

pub mod artifact_stage;
pub mod artifacts;
pub mod canvas;
pub mod cards;
pub mod chats;
pub mod composer;
pub mod diff;
pub mod dock;
pub mod documents;
pub mod files;
pub mod impact;
pub mod guide;
pub mod inspector;
pub mod linear;
pub mod scripts;
pub mod review;
pub mod run_to_test;
pub mod settings;
pub mod setup;
pub mod shell;
pub mod slack;
pub mod terminal;

use crate::{AppState, BackendEffect};
use roger_core::FeatureAction;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_SHOWN_MESSAGES: usize = 200;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureState {
    pub shell: shell::ShellState,
    pub canvas: canvas::CanvasState,
    pub composer: composer::ComposerState,
    pub cards: cards::CardsState,
    pub chats: chats::ChatsState,
    pub inspector: inspector::InspectorState,
    pub artifacts: artifacts::ArtifactsState,
    pub diff: diff::DiffState,
    pub guide: guide::GuideState,
    pub linear: linear::LinearState,
    pub slack: slack::SlackState,
    pub settings: settings::SettingsState,
    pub setup: setup::SetupState,
    pub documents: documents::DocumentsState,
    pub review: review::ReviewState,
    pub artifact_stage: artifact_stage::ArtifactStageState,
    pub run_to_test: run_to_test::RunToTestState,
    pub terminal: terminal::TerminalState,
    pub dock: dock::DockState,
    pub scripts: scripts::ScriptsState,
    pub files: files::FilesState,
    pub impact: impact::ImpactState,
}

impl FeatureState {
    /// Drops the large contents no view can be showing, because this copy is made every frame.
    pub(crate) fn trim_for_view(&mut self, task_id: Option<&str>) {
        let open = self.artifacts.open.clone();
        keep_only(&mut self.artifacts.contents, open.as_deref());
        keep_only(&mut self.artifacts.drafts, open.as_deref());
        keep_only(&mut self.artifacts.revisions, open.as_deref());
        keep_only(&mut self.artifacts.annotations, open.as_deref());
        self.artifacts.trim_documents_for_view();
        let inspector = &mut self.inspector;
        keep_only(&mut inspector.tool_calls, task_id);
        keep_only(&mut inspector.summaries, task_id);
        keep_only(&mut inspector.modified_files, task_id);
        keep_only(&mut self.guide.guides, task_id);
        let open = self.slack.open.clone();
        keep_only(&mut self.slack.conversations, open.as_deref());
        let excess = self.chats.messages.len().saturating_sub(MAX_SHOWN_MESSAGES);
        self.chats.messages.drain(..excess);
        self.chats.screenshots.clear();
    }
}

impl AppState {
    pub(crate) fn apply_feature(&mut self, action: FeatureAction) -> Option<BackendEffect> {
        match action {
            FeatureAction::Shell(action) => self.apply_shell(action),
            FeatureAction::Canvas(action) => self.apply_canvas(action),
            FeatureAction::Composer(action) => self.apply_composer(action),
            FeatureAction::Dock(action) => self.apply_dock(action),
            FeatureAction::Cards(action) => self.apply_cards(action),
            FeatureAction::Chats(action) => self.apply_chats(action),
            FeatureAction::Inspector(action) => self.apply_inspector(action),
            FeatureAction::Artifacts(action) => self.apply_artifacts(action),
            FeatureAction::Diff(action) => self.apply_diff(action),
            FeatureAction::Guide(action) => self.apply_guide(action),
            FeatureAction::Linear(action) => self.apply_linear(action),
            FeatureAction::Slack(action) => self.apply_slack(action),
            FeatureAction::Settings(action) => self.apply_settings(action),
            FeatureAction::Setup(action) => self.apply_setup(action),
            FeatureAction::Documents(action) => self.apply_documents(action),
            FeatureAction::ArtifactStage(action) => self.apply_artifact_stage(action),
            FeatureAction::Review(action) => self.apply_review(action),
            FeatureAction::RunToTest(action) => self.apply_run_to_test(action),
            FeatureAction::Terminal(action) => self.apply_terminal(action),
            FeatureAction::Scripts(action) => self.apply_scripts(action),
            FeatureAction::Files(action) => self.apply_files(action),
            FeatureAction::Impact(action) => self.apply_impact(action),
        }
    }
}

pub(crate) fn toggle(list: &mut Vec<String>, item: String) {
    match list.iter().position(|known| *known == item) {
        Some(index) => {
            list.remove(index);
        }
        None => list.push(item),
    }
}

/// Keeps only the entry a view can be showing.
pub(crate) fn keep_only<V>(map: &mut HashMap<String, V>, key: Option<&str>) {
    map.retain(|known, _| key == Some(known.as_str()));
}
