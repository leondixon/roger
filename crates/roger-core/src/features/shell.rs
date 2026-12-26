use crate::Size;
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
    /// Shows the image this far along the gallery, wrapping around.
    LightboxStep(i32),
    /// Adds to the zoom, where 1 is the size that fits the window.
    LightboxZoomBy(f32),
    LightboxZoomScale(f32),
    LightboxFit,
    /// Switches between one image pixel per point and the size that fits the window.
    LightboxActualSize,
    /// What the window that draws the lightbox found out about it.
    LightboxMeasured {
        viewport: Size,
        source: String,
        natural: Option<Size>,
        failed: bool,
    },
    /// Empties a field that `AppState::field_text` keeps.
    ClearField(String),
    /// Opens what a system notification for this chat was about.
    OpenChatTarget(String),
    Reload,
}
