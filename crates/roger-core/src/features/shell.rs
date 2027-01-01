use crate::Size;
use roger_protocol::Attachment;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShellCommand {
    NewRequest,
    Search,
    ToggleThreads,
    ToggleLinear,
    ToggleTheme,
    TogglePerformance,
    StopReply,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CompactTab {
    #[default]
    Threads,
    Cards,
    Orbit,
    Linear,
    More,
}

impl CompactTab {
    pub const ALL: [Self; 5] = [
        Self::Threads,
        Self::Cards,
        Self::Orbit,
        Self::Linear,
        Self::More,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Threads => "threads",
            Self::Cards => "cards",
            Self::Orbit => "orbit",
            Self::Linear => "linear",
            Self::More => "more",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Threads => "Threads",
            Self::Cards => "Cards",
            Self::Orbit => "Orbit",
            Self::Linear => "Linear",
            Self::More => "More",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SearchFilter {
    #[default]
    All,
    Threads,
    Commands,
}

impl SearchFilter {
    pub const ALL: [Self; 3] = [Self::All, Self::Threads, Self::Commands];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaletteCommand {
    Run(ShellCommand),
    NewRequestIn(String),
    AddProject,
    Shortcuts,
    Integrations,
    AddApiKey,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchTarget {
    Thread(String),
    Command(PaletteCommand),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiKeyAction {
    Open {
        project_id: Option<String>,
        key: Option<String>,
    },
    Close,
    SelectProject(String),
    SelectBitwardenProject(String),
    ToggleReveal,
    Submit,
    UseExisting,
    Allow {
        project_id: String,
        key: String,
    },
    Remove {
        project_id: String,
        key: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ShellAction {
    SetCompactTab(CompactTab),
    RestartBackend,
    OpenNewThread,
    CloseNewThread,
    ToggleNewThreadOptions,
    DismissToast(u64),
    RunToastAction(u64),
    HoldToast(u64),
    ReleaseToast(u64),
    MinimizeWorkerAlert,
    ExpandWorkerAlert,
    HoldWorkerAlert,
    ReleaseWorkerAlert,
    Run(ShellCommand),
    OpenSearch,
    CloseSearch,
    SearchFilter(SearchFilter),
    SearchCycleFilter,
    SearchMove(i32),
    SearchJump {
        last: bool,
    },
    SearchHighlight(usize),
    SearchChoose(SearchTarget),
    SearchSubmit,
    NavigateBack,
    NavigateForward,
    OpenProjectEditor(Option<String>),
    CloseProjectEditor,
    Project(ProjectFormAction),
    QuickPicker,
    QuickRepository(Option<String>),
    DecideTrust {
        root: String,
        trusted: bool,
    },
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
    ApiKey(ApiKeyAction),
    ClearField(String),
    OpenChatTarget(String),
    Reload,
    Refresh,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ProjectFormAction {
    BrowseFolder,
    SetColor(String),
    ToggleWorktree,
    ToggleAutoPush,
    ToggleAutoMergeBase,
    AddCommand,
    RemoveCommand(u32),
    PromoteCommand(u32),
    ToggleCommandOptions(u32),
    AskRemove,
    KeepProject,
    ConfirmRemove,
    Save,
}
