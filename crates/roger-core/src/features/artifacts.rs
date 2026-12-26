mod document;
pub use document::{CommentFilter, DocMode, DocumentAction};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ArtifactsAction {
    Open(String),
    Edit { artifact_id: String, text: String },
    Save(String),
    Discard(String),
    SetRail(bool),
    Document(DocumentAction),
}
