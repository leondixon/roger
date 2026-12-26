use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DockAction {
    ToggleSection(String),
    /// Hides a failed or cancelled thread from the dock. History still lists it.
    DismissEnded(String),
    Open(String),
    Attach(String),
    OpenMenu(String),
    Expand,
    Resume(String),
    StartNow(String),
    Cancel(String),
    Remove(String),
    CancelMerge(String),
    ShowResults(String),
    ToggleSubthreads(String),
    ShowQueuedOnly(bool),
    StopLoop {
        task_id: String,
        graceful: bool,
    },
    PickBlockers(String),
    ToggleBlocker(String),
    ConfirmBlock,
    FlagModel(String),
    FlagTier(String),
    FlagToggleSpecific,
    FlagSpecific(String),
    FlagReason(String),
    FlagToggleSwitch,
    FlagSubmit,
    CloseFlag,
    RefreshUsage(String),
    TogglePerfReadout,
    SetStripStyle(String),
}
