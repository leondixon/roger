use roger_protocol::Attachment;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ShellAction {
    DismissToast(u64),
    RunToastAction(u64),
    /// Stops a toast's timer while the pointer or focus is on it.
    HoldToast(u64),
    ReleaseToast(u64),
    OpenSearch,
    CloseSearch,
    SearchInput(String),
    NavigateBack,
    NavigateForward,
    /// `None` adds a repository.
    OpenProjectEditor(Option<String>),
    CloseProjectEditor,
    OpenLightbox {
        images: Vec<Attachment>,
        index: usize,
    },
    CloseLightbox,
    /// Opens what a system notification for this chat was about.
    OpenChatTarget(String),
    Reload,
}
