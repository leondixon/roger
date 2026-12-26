use roger_protocol::{LinearIssueRef, LinearIssueScope};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LinearAction {
    Refresh,
    SetScope(LinearIssueScope),
    ToggleFilter {
        facet: LinearFacet,
        reference: LinearIssueRef,
    },
    ClearFilters,
    SetGroupExpanded {
        key: String,
        expanded: bool,
    },
    SetPaneCollapsed(bool),
    Search(String),
    OpenWave {
        force: bool,
    },
    CloseWave,
    /// The issues and threads on screen, whose statuses are kept fresh.
    WatchStatuses(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinearFacet {
    Projects,
    Initiatives,
}
