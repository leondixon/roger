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
    Project(ProjectFormAction),
    QuickPicker,
    QuickRepository(Option<String>),
    DecideTrust { root: String, trusted: bool },
    RunAppUpdate,
    UpdateAgents,
    OpenLightbox {
        images: Vec<Attachment>,
        index: usize,
    },
    CloseLightbox,
    LightboxStep(i32),
    LightboxZoomBy(f32),
    LightboxZoomScale(f32),
    LightboxFit,
    LightboxActualSize,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProjectFormAction {
    BrowseFolder,
    SetColor(String),
    ToggleWorktree,
    ToggleAutoPush,
    AddCommand,
    RemoveCommand(u32),
    PromoteCommand(u32),
    ToggleCommandOptions(u32),
    AskRemove,
    KeepProject,
    ConfirmRemove,
    Save,
}
