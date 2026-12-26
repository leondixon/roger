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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ArtifactsAction {
    Open(String),
    Edit { artifact_id: String, text: String },
    Save(String),
    Discard(String),
    SetRail(bool),
    SetViewport(DesignViewport),
    SetAnnotate(bool),
    SetVariant(String),
    SetLiveEdit(bool),
    SaveDesign,
    DiscardDesign,
    CopyHtml,
    DropPin,
    CancelPin,
    Sandbox(SandboxStep),
    Document(DocumentAction),
}
