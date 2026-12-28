mod document;
pub use document::{CommentFilter, DocMode, DocumentAction};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DesignViewport {
    #[default]
    Desktop,
    Tablet,
    Mobile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxStep {
    Start,
    Reset,
    Stop,
    Dismiss,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageCompareMode {
    #[default]
    SideBySide,
    Slider,
    Difference,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ImageCompareAction {
    Toggle {
        before_id: String,
        after_id: String,
    },
    SetMode(ImageCompareMode),
    SetSplit(f32),
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TestResultsFilter {
    Failed,
    Skipped,
    Passed,
    #[default]
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestResultsAction {
    SetFilter {
        artifact_id: String,
        filter: TestResultsFilter,
    },
    ToggleCase {
        artifact_id: String,
        case_id: usize,
    },
    CopyCase {
        artifact_id: String,
        case_id: usize,
    },
    SendFailures(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArtifactZoom {
    In,
    Out,
    Reset,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ArtifactsAction {
    Open(String),
    Edit { artifact_id: String, text: String },
    Save(String),
    Discard(String),
    SetRail(bool),
    Zoom(ArtifactZoom),
    SetViewport(DesignViewport),
    SetAnnotate(bool),
    SetVariant(String),
    SetLiveEdit(bool),
    CopyHtml,
    DropPin,
    CancelPin,
    Sandbox(SandboxStep),
    Document(DocumentAction),
    ImageCompare(ImageCompareAction),
    TestResults(TestResultsAction),
}
