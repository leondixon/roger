use crate::web::WebEvent;
use serde::{Deserialize, Serialize};

/// Something a view asks the operating system for. The outcome comes back as a [`NativeEvent`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeAction {
    OpenExternal(String),
    OpenPath(String),
    RevealInFinder(String),
    CopyText(String),
    /// Copies an image the backend serves.
    CopyImage {
        url: String,
    },
    /// Saves a file the backend serves to a place the user picks.
    SaveAttachment {
        url: String,
        filename: Option<String>,
    },
    PickFiles,
    PickDirectory,
    SetQuickEntry {
        enabled: Option<bool>,
        shortcut: Option<String>,
    },
    CheckForUpdate,
    DownloadUpdate,
    InstallUpdate,
    /// Turns a [`PerfSample`] every second on or off.
    WatchPerf(bool),
    /// Gives the keyboard to a page. A focused page element asks for this by itself.
    EnterPage {
        surface_id: String,
    },
    /// Delivers `json` to the page as a `message` event.
    PostWebMessage {
        surface_id: String,
        json: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NativeEvent {
    FilesPicked(Vec<PickedFile>),
    DirectoryPicked(String),
    Info(String),
    Failed(String),
    /// A file was written where the user asked.
    Saved {
        path: String,
    },
    QuickEntry(QuickEntryStatus),
    AppUpdate(AppUpdateStatus),
    PerfSample(PerfSample),
    WindowFocused(bool),
    Web(WebEvent),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickedFile {
    pub path: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub is_image: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickEntryStatus {
    pub enabled: bool,
    pub shortcut: String,
    pub registered: bool,
    pub error: Option<String>,
    pub platform: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AppUpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Ready,
    Error,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    pub enabled: bool,
    pub state: AppUpdateState,
    pub current_version: String,
    pub latest_version: Option<String>,
    /// 0 to 1 while downloading.
    pub progress: f64,
    pub error: Option<String>,
    pub release_url: Option<String>,
    pub checked_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfProcessUsage {
    pub pid: u32,
    pub cpu_seconds: f64,
    pub memory_mb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfSample {
    pub at_ms: u64,
    pub renderer: Option<PerfProcessUsage>,
    pub gpu: Option<PerfProcessUsage>,
    pub software: Vec<String>,
}
