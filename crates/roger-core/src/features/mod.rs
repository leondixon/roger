mod artifact_stage;
mod artifacts;
mod canvas;
mod cards;
mod chats;
mod composer;
mod define;
mod diff;
mod dock;
mod documents;
mod files;
mod guide;
mod impact;
mod inspector;
mod linear;
mod review;
mod run_to_test;
mod scripts;
mod settings;
mod setup;
mod shell;
mod slack;
mod terminal;

pub use artifact_stage::ArtifactStageAction;
pub use artifacts::{
    ArtifactZoom, ArtifactsAction, CommentFilter, DesignViewport, DocMode, DocumentAction,
    ImageCompareAction, ImageCompareMode, SandboxStep, TestResultsAction, TestResultsFilter,
};
pub use canvas::CanvasAction;
pub use cards::{
    ApprovalField, CardRouting, CardsAction, HoldAction, InlinePlanViewMode, MachineRunAction,
    McpCardAction, McpEditing, PermissionTier, ResultsAction, SidePlanView, TerminalCardAction, VaultCardAction,
    WorkerPairCardAction, WorkspaceRepoCardAction,
};
pub use chats::{ChatPane, ChatsAction, OutcomeApply};
pub use composer::ComposerAction;
pub use define::DefineAction;
pub use diff::DiffAction;
pub use dock::DockAction;
pub use documents::DocumentsAction;
pub use files::{FileBackdrop, FileCopy, FilesAction, ImageZoom};
pub use guide::GuideAction;
pub use impact::ImpactAction;
pub use inspector::InspectorAction;
pub use linear::{LinearAction, LinearFacet, WaveSection};
pub use review::{MergeChoice, ReviewAction};
pub use run_to_test::RunToTestAction;
pub use scripts::ScriptsAction;
pub use settings::{FallbackProfile, RecordTarget, SettingsAction, TierPick};
pub use setup::SetupAction;
pub use shell::{
    ApiKeyAction, CompactTab, PaletteCommand, ProjectFormAction, SearchFilter, SearchTarget,
    ShellAction, ShellCommand,
};
pub use slack::{SlackAction, SlackAddTarget};
pub use terminal::TerminalAction;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum FeatureAction {
    Shell(ShellAction),
    Canvas(CanvasAction),
    Composer(ComposerAction),
    Define(DefineAction),
    Dock(DockAction),
    Cards(CardsAction),
    Chats(ChatsAction),
    Inspector(InspectorAction),
    Artifacts(ArtifactsAction),
    Diff(DiffAction),
    Guide(GuideAction),
    Linear(LinearAction),
    Slack(SlackAction),
    Settings(SettingsAction),
    Setup(SetupAction),
    Documents(DocumentsAction),
    ArtifactStage(ArtifactStageAction),
    Review(ReviewAction),
    RunToTest(RunToTestAction),
    Terminal(TerminalAction),
    Scripts(ScriptsAction),
    Files(FilesAction),
    Impact(ImpactAction),
}

macro_rules! feature_actions {
    ($($variant:ident($action:ident)),+ $(,)?) => {
        $(impl From<$action> for crate::UiAction {
            fn from(action: $action) -> Self {
                Self::Feature(Box::new(FeatureAction::$variant(action)))
            }
        })+
    };
}

feature_actions! {
    Shell(ShellAction),
    Canvas(CanvasAction),
    Composer(ComposerAction),
    Define(DefineAction),
    Dock(DockAction),
    Cards(CardsAction),
    Chats(ChatsAction),
    Inspector(InspectorAction),
    Artifacts(ArtifactsAction),
    Diff(DiffAction),
    Guide(GuideAction),
    Linear(LinearAction),
    Slack(SlackAction),
    Settings(SettingsAction),
    Setup(SetupAction),
    Documents(DocumentsAction),
    ArtifactStage(ArtifactStageAction),
    Review(ReviewAction),
    RunToTest(RunToTestAction),
    Terminal(TerminalAction),
    Scripts(ScriptsAction),
    Files(FilesAction),
    Impact(ImpactAction),
}
